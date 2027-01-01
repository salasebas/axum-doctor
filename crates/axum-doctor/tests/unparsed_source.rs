use std::collections::BTreeSet;
use std::fs;
use std::process::{Command, Output};

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::{
    run_check, run_editor_check, FileOverlay, JsonReport, ScanOptions, ScanReport, Severity,
    SourceRange,
};
use camino::Utf8PathBuf;
use tempfile::TempDir;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const RULE: &str = "AXD0008";
const ADMIN: &str = "fn show_key() { dbg!(1); }\n";
const LIB: &str = "mod admin;\n\
                   // axum-doctor: ignore AXD7003 reason=\"left over\"\n\
                   fn f() {}\n";

struct Project {
    _dir: TempDir,
    root: Utf8PathBuf,
}

impl Project {
    fn new() -> TestResult<Self> {
        let dir = tempfile::tempdir()?;
        let root = Utf8PathBuf::try_from(dir.path().canonicalize()?)?;
        fs::create_dir_all(root.join("axum/src"))?;
        fs::create_dir(root.join("src"))?;
        fs::write(
            root.join("axum/Cargo.toml"),
            "[package]\nname = 'axum'\nversion = '0.8.0'\nedition = '2021'\n",
        )?;
        fs::write(root.join("axum/src/lib.rs"), "")?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
             [dependencies]\naxum = { path = 'axum' }\n\
             [workspace]\nresolver = '2'\nexclude = ['axum']\n",
        )?;
        let project = Self { _dir: dir, root };
        project.configure("")?;
        project.write("src/lib.rs", LIB)?;
        project.write("src/admin.rs", ADMIN)?;
        Ok(project)
    }

    fn write(&self, path: &str, text: &str) -> TestResult {
        Ok(fs::write(self.root.join(path), text)?)
    }

    fn break_admin(&self) -> TestResult {
        self.write("src/admin.rs", &format!("{ADMIN}fn broken( {{\n"))
    }

    fn configure(&self, rules: &str) -> TestResult {
        self.write(
            "axum-doctor.toml",
            &format!("version = 1\n[rules]\nAXD7003.enabled = true\n{rules}\n"),
        )
    }

    fn options(&self) -> ScanOptions {
        ScanOptions {
            manifest_path: Some(self.root.join("Cargo.toml")),
            offline: true,
            ..ScanOptions::default()
        }
    }

    fn cli(&self, args: &[&str]) -> TestResult<Output> {
        Ok(Command::cargo_bin("cargo-axum-doctor")?
            .args(args)
            .arg("--offline")
            .arg("--manifest-path")
            .arg(self.root.join("Cargo.toml"))
            .output()?)
    }
}

fn ids(report: &ScanReport) -> Vec<&str> {
    report.diagnostics.iter().map(|d| d.id.as_str()).collect()
}

fn severity(report: &ScanReport) -> Option<Severity> {
    let found = report.diagnostics.iter().find(|d| d.id == RULE)?;
    Some(found.severity)
}

#[test]
fn an_unparsed_file_fails_the_default_check() -> TestResult {
    let project = Project::new()?;
    assert_eq!(project.cli(&["check"])?.status.code(), Some(0));

    project.break_admin()?;
    let output = project.cli(&["check"])?;
    let stdout = String::from_utf8(output.stdout)?;
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("src/admin.rs:2:12"), "{stdout}");

    let output = project.cli(&["check", "--fail-on", "off"])?;
    assert_eq!(output.status.code(), Some(0));
    Ok(())
}

#[test]
fn editor_scans_lower_the_severity_unless_configured() -> TestResult {
    let project = Project::new()?;
    let scan = || -> TestResult<_> {
        let overlay = FileOverlay::new("src/admin.rs", "fn broken( {", "1");
        Ok(severity(&run_editor_check(
            &project.options(),
            vec![overlay],
        )?))
    };
    assert_eq!(scan()?, Some(Severity::Info));

    for (config, expected) in [
        ("AXD0008 = 'warn'", Some(Severity::Warn)),
        ("AXD0008 = 'off'", None),
        ("[rules.AXD0008]\nenabled = false", None),
    ] {
        project.configure(config)?;
        assert_eq!(scan()?, expected, "{config}");
    }
    Ok(())
}

#[test]
fn unparsed_files_bypass_changed_ranges_and_keep_their_identity() -> TestResult {
    let project = Project::new()?;
    let introduced = |base: &ScanReport| -> TestResult<_> {
        fs::write(
            project.root.join("base.json"),
            serde_json::to_vec(&JsonReport::from(base))?,
        )?;
        Ok(severity(&run_check(&ScanOptions {
            introduced_only: true,
            base_report: Some("base.json".into()),
            changed_ranges: vec![SourceRange::new("src/admin.rs", 1, 1, 1, 1, None)],
            ..project.options()
        })?))
    };
    let clean = run_check(&project.options())?;
    project.break_admin()?;
    assert_eq!(introduced(&clean)?, Some(Severity::Error));

    let broken = run_check(&project.options())?;
    project.write("src/admin.rs", "\n\nfn x() { let = 3; }\n")?;
    assert_eq!(introduced(&broken)?, None);
    Ok(())
}

#[test]
fn incomplete_scans_do_not_call_suppressions_or_baseline_entries_stale() -> TestResult {
    let project = Project::new()?;
    let complete = run_check(&project.options())?;
    assert_eq!(ids(&complete), ["AXD4004", "AXD0007"]);
    assert!(project.cli(&["baseline", "--write"])?.status.success());

    project.break_admin()?;
    for config in ["", "AXD0008 = 'off'"] {
        project.configure(config)?;
        let report = run_check(&project.options())?;
        assert!(!ids(&report).contains(&"AXD0007"), "{config}");
        let report = run_check(&ScanOptions {
            baseline: Some("axum-doctor-baseline.json".into()),
            ..project.options()
        })?;
        assert_eq!(report.summary.baseline_stale, 0, "{config}");
    }
    Ok(())
}

#[test]
fn baseline_commands_refuse_an_incomplete_scan() -> TestResult {
    let project = Project::new()?;
    let baseline = project.root.join("axum-doctor-baseline.json");
    assert!(project.cli(&["baseline", "--write"])?.status.success());
    let before = fs::read_to_string(&baseline)?;
    project.break_admin()?;
    let unparsed_admin = format!("{}:2:12", project.root.join("src").join("admin.rs"));

    for config in ["", "AXD0008 = 'off'"] {
        project.configure(config)?;
        for operation in ["--write", "--check", "--prune"] {
            let output = project.cli(&["baseline", operation])?;
            let stderr = String::from_utf8(output.stderr)?;
            assert_eq!(output.status.code(), Some(2), "{operation}: {stderr}");
            assert!(stderr.contains(&unparsed_admin), "{stderr}");
            assert_eq!(fs::read_to_string(&baseline)?, before, "{operation}");
        }
    }

    project.configure("[paths]\nexclude = ['src/admin.rs']")?;
    let output = project.cli(&["baseline", "--prune"])?;
    assert!(output.status.success());
    assert_ne!(fs::read_to_string(&baseline)?, before);
    Ok(())
}

#[test]
fn unparsed_files_with_non_ascii_names_keep_separate_identities() -> TestResult {
    let project = Project::new()?;
    project.write("src/α.rs", "fn broken( {")?;
    project.write("src/β.rs", "fn broken( {")?;
    let report = run_check(&project.options())?;
    let fingerprints = report
        .diagnostics
        .iter()
        .filter(|d| d.id == RULE)
        .map(|d| d.fingerprint.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(fingerprints.len(), 2, "{fingerprints:?}");
    Ok(())
}

#[test]
fn inspect_warns_about_unparsed_files() -> TestResult {
    let project = Project::new()?;
    project.break_admin()?;
    let unparsed_admin = format!("{}:2:12", project.root.join("src").join("admin.rs"));
    for command in ["routes", "modules"] {
        let output = project.cli(&["inspect", command])?;
        let stderr = String::from_utf8(output.stderr)?;
        assert!(output.status.success(), "{stderr}");
        assert!(stderr.contains(&unparsed_admin), "{command}: {stderr}");
    }
    Ok(())
}
