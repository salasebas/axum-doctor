use std::fs;
use std::process::Command;

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::{run_check, ScanOptions, ScanReport};
use camino::Utf8PathBuf;
use serde_json::Value;
use tempfile::TempDir;

use crate::support::lockfile::lock_dependencies;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const RULE: &str = "AXD9001";
const ENABLE: &str = "[rules]\nAXD9001 = 'warn'";
const ROUTE: &str = "async fn main() { axum::serve(listener, app()).await; } fn app() -> Router { Router::new().route(\"/users\", post(add)) }";

struct Project {
    root: Utf8PathBuf,
    _dir: TempDir,
}

impl Project {
    fn new(source: &str) -> TestResult<Self> {
        let dir = tempfile::tempdir()?;
        let root = Utf8PathBuf::try_from(dir.path().to_path_buf())?;
        fs::create_dir(root.join("src"))?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
             [dependencies]\naxum = '0.8'\n\
             [workspace]\nresolver = '2'\n",
        )?;
        fs::write(root.join("src/main.rs"), source)?;
        lock_dependencies(root.as_std_path())?;
        Ok(Self { root, _dir: dir })
    }

    fn configure(&self, toml: &str) -> TestResult {
        Ok(fs::write(self.root.join("axum-doctor.toml"), toml)?)
    }

    fn check(&self, baseline: Option<&str>) -> TestResult<ScanReport> {
        Ok(run_check(&ScanOptions {
            manifest_path: Some(self.root.join("Cargo.toml")),
            baseline: baseline.map(Utf8PathBuf::from),
            offline: true,
            ..ScanOptions::default()
        })?)
    }

    fn baseline(&self, operation: &str) -> TestResult {
        let manifest = self.root.join("Cargo.toml");
        cli(&[
            "baseline",
            operation,
            "--offline",
            "--manifest-path",
            manifest.as_str(),
        ])?;
        Ok(())
    }
}

fn cli(args: &[&str]) -> TestResult<String> {
    let output = Command::cargo_bin("cargo-axum-doctor")?
        .args(args)
        .output()?;
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        output.status.success(),
        "{args:?}: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(stdout)
}

fn reports(report: &ScanReport, rule: &str) -> bool {
    report.diagnostics.iter().any(|d| d.id == rule)
}

#[test]
fn opted_in_auth_checks_read_production_identifiers_only() -> TestResult {
    let project = Project::new(&format!(
        "{ROUTE}\n#[allow(Auth)] async fn add() {{ #[cfg(test)] let _ = Auth; }}"
    ))?;
    project.configure(ENABLE)?;
    assert!(reports(&project.check(None)?, RULE));
    for handler in [
        "#[guard::Auth] async fn add() {}",
        "pub(crate) async fn add(user: Auth) {}",
        "async fn add() { check!(r#Auth); }",
    ] {
        fs::write(
            project.root.join("src/main.rs"),
            format!("{ROUTE}\n{handler}"),
        )?;
        assert!(!reports(&project.check(None)?, RULE), "{handler}");
    }
    Ok(())
}

#[cfg(feature = "unstable-api")]
#[test]
fn snapshot_ranges_include_outer_attributes_and_qualifiers() -> TestResult {
    let project = Project::new(
        r#"  #[allow(dead_code)]
pub mod api {
    /// Handler
    pub async fn add() {
    }
}
  pub(crate) fn other() { #![allow(unused)] }
  const unsafe extern "C" fn run() {}"#,
    )?;
    crate::support::stubs::stub_dependencies(project.root.as_std_path())?;
    let (snapshot, _) = axum_doctor::unstable::build_project_snapshot(&ScanOptions {
        manifest_path: Some(project.root.join("Cargo.toml")),
        offline: true,
        ..ScanOptions::default()
    })?;
    let file = snapshot
        .source_index
        .files
        .first()
        .ok_or("missing source")?;
    let module = file.modules.first().ok_or("missing module")?;
    assert_eq!((module.span.line, module.span.column), (1, 3));
    let at = |line, column| proc_macro2::LineColumn { line, column };
    let ranges = file
        .functions
        .iter()
        .map(|function| function.range.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        ranges,
        [at(3, 4)..at(5, 5), at(7, 2)..at(7, 45), at(8, 2)..at(8, 37)]
    );
    Ok(())
}

#[test]
fn rules_and_explain_show_when_each_rule_runs() -> TestResult {
    let rows = cli(&["rules"])?;
    let entries: Vec<Value> = serde_json::from_str(&cli(&["rules", "--format", "json"])?)?;
    for (id, runs_when, enabled) in [
        ("AXD2003", "always", true),
        ("AXD4004", "before-release", true),
        (RULE, "opt-in", false),
    ] {
        let row = rows.lines().find(|line| line.starts_with(id));
        assert!(
            row.is_some_and(|row| row.ends_with(&format!("\t{runs_when}"))),
            "{rows}"
        );
        let explained = cli(&["explain", id])?;
        for line in [
            format!("Runs: {runs_when}"),
            format!("Enabled by default: {enabled}"),
        ] {
            assert!(explained.lines().any(|text| text == line), "{explained}");
        }

        let entry = entries
            .iter()
            .find(|entry| entry["id"] == id)
            .ok_or("rule missing from the JSON catalog")?;
        assert_eq!(entry["enabled_by_default"], enabled);
        assert_eq!(entry["runs_when"], runs_when);
        let explained: Value = serde_json::from_str(&cli(&["explain", id, "--format", "json"])?)?;
        assert_eq!(&explained, entry);
    }
    Ok(())
}

#[test]
fn the_rules_that_dev_skips_are_fixed() -> TestResult {
    let entries: Vec<Value> = serde_json::from_str(&cli(&["rules", "--format", "json"])?)?;
    let ids = entries
        .iter()
        .filter(|entry| entry["runs_when"] == "before-release")
        .filter_map(|entry| entry["id"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["AXD0003", "AXD4004", "AXD8003"]);
    Ok(())
}

#[test]
fn the_profile_chooses_rules_without_an_explicit_setting() -> TestResult {
    let project = Project::new(&format!("{ROUTE}\nfn debug() {{ dbg!(1); }}"))?;
    crate::support::stubs::stub_dependencies(project.root.as_std_path())?;
    let manifest = project.root.join("Cargo.toml");
    let ids = |config: &str, args: &[&str]| -> TestResult<Vec<String>> {
        project.configure(config)?;
        let common = ["--offline", "--fail-on", "off", "--format", "json"];
        let args = [args, &common, &["--manifest-path", manifest.as_str()]].concat();
        let report: Value = serde_json::from_str(&cli(&args)?)?;
        let mut ids = report["diagnostics"]
            .as_array()
            .ok_or("missing diagnostics")?
            .iter()
            .filter_map(|finding| finding["id"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        ids.retain(|id| ["AXD4004", RULE].contains(&id.as_str()));
        ids.sort();
        Ok(ids)
    };
    let dev = &["check", "--profile", "dev"][..];
    for (config, args, expected) in [
        ("", &["check"][..], &["AXD4004"][..]),
        ("", dev, &[]),
        ("", &["ci"], &["AXD4004"]),
        ("[rules]\nAXD9001 = 'warn'", dev, &[RULE]),
        ("[rules]\nAXD4004 = 'warn'", dev, &["AXD4004"]),
    ] {
        assert_eq!(ids(config, args)?, expected, "{config:?} {args:?}");
    }
    Ok(())
}

#[test]
fn inspect_config_shows_effective_activation() -> TestResult {
    let project = Project::new(ROUTE)?;
    project.configure(
        "profile = 'dev'\n[rules]\nAXD9001 = { confidence = 'high' }\nAXD6001 = {}\nAXD4004 = {}",
    )?;
    let manifest = project.root.join("Cargo.toml");
    let config = cli(&[
        "inspect",
        "config",
        "--offline",
        "--manifest-path",
        manifest.as_str(),
    ])?;
    for line in [
        "AXD9001: enabled=true",
        "AXD6001: enabled=false",
        "AXD4004: enabled=false",
    ] {
        assert!(config.contains(line), "{line}: {config}");
    }
    Ok(())
}

#[test]
fn a_suppression_is_unused_only_while_its_rule_is_on() -> TestResult {
    let directive = format!("// web-doctor: ignore {RULE} reason=\"reviewed\"");
    let needed = Project::new(&format!("{directive}\n{ROUTE}"))?;
    let leftover = Project::new(&format!("{directive}\nfn app() {{}}"))?;
    for (config, unused) in [
        ("", false),
        ("[rules]\nAXD9001 = 'off'", false),
        (ENABLE, true),
    ] {
        needed.configure(config)?;
        leftover.configure(config)?;
        assert!(!reports(&needed.check(None)?, "AXD0007"), "{config}");
        assert_eq!(
            reports(&leftover.check(None)?, "AXD0007"),
            unused,
            "{config}"
        );
    }
    Ok(())
}

#[test]
fn a_baseline_keeps_its_entries_while_their_rule_is_off() -> TestResult {
    let project = Project::new(ROUTE)?;
    let path = project.root.join("axum-doctor-baseline.json");
    let file = Some("axum-doctor-baseline.json");
    project.configure(ENABLE)?;
    assert!(reports(&project.check(None)?, RULE));
    project.baseline("--write")?;
    let written = fs::read_to_string(&path)?;
    assert!(written.contains(RULE));

    project.configure("")?;
    assert_eq!(project.check(file)?.summary.baseline_stale, 0);
    project.baseline("--check")?;
    project.baseline("--prune")?;
    assert_eq!(fs::read_to_string(&path)?, written);

    project.configure(ENABLE)?;
    assert!(!reports(&project.check(file)?, RULE));
    Ok(())
}
