#[path = "support/cargo_home.rs"]
mod cargo_home;

use std::fs;
use std::path::Path;
use std::process::Command;

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::{run_check, FileOverlay, JsonReport, ScanOptions, SourceRange};
use camino::Utf8PathBuf;
use cargo_home::use_private_cargo_home;
use tempfile::TempDir;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const SOURCE: &str = "pub fn app() { dbg!(1); }";
const ROOT: &str = "root:src/lib.rs";
const CHILD: &str = "child:crates/child/src/lib.rs";
const API: &str = "api:services/http/api/src/lib.rs";

fn workspace() -> TestResult<(TempDir, ScanOptions)> {
    use_private_cargo_home();
    let dir = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(dir.path().canonicalize()?)?;
    for (name, path) in [
        ("root", ""),
        ("child", "crates/child"),
        ("api", "services/http/api"),
        ("axum", "axum"),
    ] {
        let package = root.join(path);
        fs::create_dir_all(package.join("src"))?;
        let mut manifest =
            format!("[package]\nname = '{name}'\nversion = '0.8.0'\nedition = '2021'\n");
        if name == "root" {
            manifest.push_str(
                "[workspace]\n\
                 members = ['crates/child', 'services/http/api', 'axum']\n\
                 [workspace.dependencies]\n\
                 axum = { path = 'axum' }\n",
            );
        }
        if name != "axum" {
            manifest.push_str("[dependencies]\naxum.workspace = true\n");
        }
        fs::write(package.join("Cargo.toml"), manifest)?;
        fs::write(package.join("src/lib.rs"), SOURCE)?;
    }
    Ok((
        dir,
        ScanOptions {
            manifest_path: Some(root.join("Cargo.toml")),
            offline: true,
            ..ScanOptions::default()
        },
    ))
}

fn findings(options: &ScanOptions) -> TestResult<Vec<String>> {
    let mut findings = Vec::new();
    for diagnostic in run_check(options)?.diagnostics {
        if diagnostic.id == "AXD4004" {
            let package = diagnostic.package.ok_or("missing package")?;
            let file = diagnostic.span.ok_or("missing source span")?.file;
            findings.push(format!("{package}:{file}"));
        }
    }
    findings.sort();
    Ok(findings)
}

#[test]
fn defaults_scan_each_selected_package_src_only() -> TestResult {
    let (dir, options) = workspace()?;
    let fixture = dir.path().join("services/http/api/tests/fixture/src");
    fs::create_dir_all(&fixture)?;
    fs::write(fixture.join("lib.rs"), SOURCE)?;
    assert_eq!(findings(&options)?, [API, CHILD, ROOT]);
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_unreadable_directory_fails_the_scan_only_where_sources_can_be() -> TestResult {
    use std::os::unix::fs::PermissionsExt;

    let (dir, options) = workspace()?;
    let locked = tempfile::tempdir()?;
    fs::set_permissions(locked.path(), fs::Permissions::from_mode(0o000))?;
    let runs_as_root = fs::read_dir(locked.path()).is_ok();
    fs::set_permissions(locked.path(), fs::Permissions::from_mode(0o700))?;
    if runs_as_root {
        eprintln!("skipped: root can read every directory");
        return Ok(());
    }

    let scan_with_unreadable = |path: &str| -> TestResult<_> {
        let path = dir.path().join(path);
        fs::create_dir(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;
        let result = run_check(&options);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
        Ok(result)
    };

    let findings = scan_with_unreadable("pgdata")??.diagnostics;
    assert_eq!(findings.iter().filter(|d| d.id == "AXD4004").count(), 3);

    let inside = scan_with_unreadable("src/private")?;
    assert_eq!(inside.err().map(|error| error.exit_code()), Some(4));
    Ok(())
}

#[test]
fn selecting_the_root_skips_other_members() -> TestResult {
    let (_dir, mut options) = workspace()?;
    options.package = Some("root".into());
    assert_eq!(findings(&options)?, [ROOT]);
    Ok(())
}

#[test]
fn selecting_one_member_keeps_workspace_relative_findings() -> TestResult {
    let (_dir, mut options) = workspace()?;
    options.package = Some("child".into());
    assert_eq!(findings(&options)?, [CHILD]);

    options.overlays = vec![FileOverlay::new("src/nested.rs", SOURCE, "1")];
    let report = run_check(&options)?;
    let expected =
        "AXD4004:child:crates/child/src/nested.rs:symbol-nested-app:dbg-in-production-code";
    assert!(report.diagnostics.iter().any(|d| d.fingerprint == expected));
    Ok(())
}

#[test]
fn an_ignore_only_suppresses_the_finding_in_its_own_member() -> TestResult {
    let (dir, options) = workspace()?;
    fs::write(
        dir.path().join("crates/child/src/lib.rs"),
        format!(r#"{SOURCE} // web-doctor: ignore AXD4004 reason="local test""#),
    )?;
    assert_eq!(findings(&options)?, [API, ROOT]);
    Ok(())
}

#[test]
fn an_unused_ignore_is_identified_by_the_member_that_owns_its_file() -> TestResult {
    let (dir, options) = workspace()?;
    for package in ["", "crates/child", "services/http/api"] {
        fs::write(
            dir.path().join(package).join("src/lib.rs"),
            r#"pub fn app() {} // web-doctor: ignore AXD4004 reason="stale""#,
        )?;
    }
    let mut fingerprints = run_check(&options)?
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.id == "AXD0007")
        .map(|diagnostic| diagnostic.fingerprint)
        .collect::<Vec<_>>();
    fingerprints.sort();
    assert_eq!(
        fingerprints,
        [API, CHILD, ROOT].map(|owner| format!("AXD0007:{owner}:symbol-app:unused-suppression"))
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn backslashes_in_a_file_name_do_not_borrow_another_files_function() -> TestResult {
    let (dir, mut options) = workspace()?;
    options.package = Some("child".into());
    let src = dir.path().join("crates/child/src");
    fs::create_dir(src.join("a"))?;
    fs::write(src.join("a/b.rs"), "pub fn nested() { dbg!(1); }")?;
    fs::write(src.join(r"a\\b.rs"), "pub fn odd() { dbg!(1); }")?;
    let mut anchors = run_check(&options)?
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.id == "AXD4004")
        .filter_map(|diagnostic| Some(diagnostic.fingerprint.split(':').nth(3)?.to_owned()))
        .collect::<Vec<_>>();
    anchors.sort();
    assert_eq!(
        anchors,
        ["symbol-a-b-nested", r"symbol-a\\b-odd", "symbol-app"]
    );
    Ok(())
}

#[test]
fn changed_files_and_ranges_select_only_the_matching_workspace_file() -> TestResult {
    let (dir, mut options) = workspace()?;
    let root = Utf8PathBuf::try_from(dir.path().canonicalize()?)?;
    let base = run_check(&options)?;
    fs::write(
        root.join("base.json"),
        serde_json::to_vec(&JsonReport::from(&base))?,
    )?;
    for path in [
        "src/new.rs",
        "crates/child/src/new.rs",
        "services/http/api/src/new.rs",
    ] {
        fs::write(root.join(path), SOURCE)?;
    }
    options.introduced_only = true;
    options.base_report = Some(root.join("base.json"));
    for (file, expected) in [
        ("crates/child/src/new.rs", "child:crates/child/src/new.rs"),
        ("src/new.rs", "root:src/new.rs"),
    ] {
        for path in [Utf8PathBuf::from(file), root.join(file)] {
            let by_file = ScanOptions {
                changed_files: vec![path.clone()],
                ..options.clone()
            };
            assert_eq!(findings(&by_file)?, [expected], "changed file {path}");
            let by_range = ScanOptions {
                changed_ranges: vec![SourceRange::new(&path, 1, 1, 1, 80, None)],
                ..options.clone()
            };
            assert_eq!(findings(&by_range)?, [expected], "changed range {path}");
        }
    }
    Ok(())
}

#[test]
fn inspect_reports_the_absolute_path_of_an_unparsed_member_file() -> TestResult {
    let (dir, _) = workspace()?;
    let file = dir.path().canonicalize()?.join("crates/child/src/lib.rs");
    fs::write(&file, "fn broken( {")?;
    let output = Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(dir.path())
        .args(["inspect", "modules", "--offline"])
        .output()?;
    let stderr = String::from_utf8(output.stderr)?;
    assert!(output.status.success(), "{stderr}");
    let reported = stderr
        .split_once("could not parse ")
        .and_then(|(_, rest)| rest.split_once(":1:"))
        .map(|(path, _)| Path::new(path))
        .ok_or_else(|| stderr.clone())?;
    assert!(reported.is_absolute(), "{stderr}");
    assert_eq!(reported.canonicalize()?, file);
    Ok(())
}

#[test]
fn sarif_locations_distinguish_members_with_the_same_source_layout() -> TestResult {
    let (dir, _) = workspace()?;
    let output = Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(dir.path())
        .args([
            "check",
            "--offline",
            "--format",
            "sarif",
            "--fail-on",
            "off",
        ])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let sarif: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let mut uris = sarif["runs"][0]["results"]
        .as_array()
        .ok_or("missing SARIF results")?
        .iter()
        .filter(|result| result["ruleId"] == "AXD4004")
        .map(|result| {
            result["locations"][0]["physicalLocation"]["artifactLocation"]["uri"]
                .as_str()
                .ok_or("missing SARIF URI")
        })
        .collect::<Result<Vec<_>, _>>()?;
    uris.sort_unstable();
    assert_eq!(
        uris,
        [
            "crates/child/src/lib.rs",
            "services/http/api/src/lib.rs",
            "src/lib.rs"
        ]
    );
    Ok(())
}

#[test]
fn broad_globs_respect_unselected_members_and_scan_each_owner_once() -> TestResult {
    let (dir, mut options) = workspace()?;
    fs::write(
        dir.path().join("web-doctor.toml"),
        "[paths]\ninclude = ['**/*.rs']",
    )?;
    assert_eq!(findings(&options)?, [API, CHILD, ROOT]);
    options.package = Some("root".into());
    assert_eq!(findings(&options)?, [ROOT]);
    Ok(())
}

#[test]
fn explicit_paths_are_workspace_relative_even_when_include_matches_the_default() -> TestResult {
    let (dir, options) = workspace()?;
    let config = dir.path().join("web-doctor.toml");
    fs::write(&config, "[paths]\ninclude = ['src/**/*.rs']")?;
    assert_eq!(findings(&options)?, [ROOT]);
    fs::write(&config, "[paths]\ninclude = []")?;
    assert!(findings(&options)?.is_empty());
    fs::write(
        &config,
        "[paths]\n\
         include = ['services/**/src/**/*.rs', 'crates/**/src/**/*.rs']\n\
         exclude = ['crates/child/src/**']",
    )?;
    assert_eq!(findings(&options)?, [API]);
    Ok(())
}

#[test]
fn exclude_without_include_preserves_package_defaults() -> TestResult {
    let (dir, options) = workspace()?;
    fs::write(
        dir.path().join("web-doctor.toml"),
        "[paths]\nexclude = ['crates/child/src/**']",
    )?;
    assert_eq!(findings(&options)?, [API, ROOT]);
    Ok(())
}

#[test]
fn relative_overlays_resolve_once_per_scan() -> TestResult {
    let (_dir, mut options) = workspace()?;
    options.overlays = vec![
        FileOverlay::new("src/lib.rs", "", "1"),
        FileOverlay::new("services/http/api/src/new.rs", SOURCE, "2"),
    ];
    assert_eq!(
        findings(&options)?,
        [API, "api:services/http/api/src/new.rs", CHILD]
    );

    options.package = Some("child".into());
    options.overlays = vec![FileOverlay::new("src/lib.rs", "", "3")];
    assert!(findings(&options)?.is_empty());
    Ok(())
}

#[test]
fn overlays_belong_only_to_their_nested_member() -> TestResult {
    let (dir, mut options) = workspace()?;
    fs::write(
        dir.path().join("web-doctor.toml"),
        "[paths]\ninclude = ['**/*.rs']",
    )?;
    let src = Utf8PathBuf::try_from(dir.path().canonicalize()?)?.join("services/http/api/src");
    options.overlays = vec![
        FileOverlay::new(src.join("lib.rs"), "", "1"),
        FileOverlay::new(src.join("new/module.rs"), SOURCE, "2"),
    ];
    assert_eq!(
        findings(&options)?,
        ["api:services/http/api/src/new/module.rs", CHILD, ROOT]
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinks_cannot_import_sources_or_overlays_from_other_members() -> TestResult {
    use std::os::unix::fs::symlink;

    let (dir, mut options) = workspace()?;
    let src = dir.path().join("src");
    symlink("../crates/child/src/lib.rs", src.join("foreign.rs"))?;
    symlink("../services/http/api/src", src.join("linked"))?;
    symlink("lib.rs", src.join("local.rs"))?;
    options.package = Some("root".into());
    options
        .overlays
        .push(FileOverlay::new("src/linked/new.rs", SOURCE, "1"));
    assert_eq!(findings(&options)?, [ROOT]);
    Ok(())
}

#[test]
fn inspect_config_distinguishes_package_defaults_from_workspace_includes() -> TestResult {
    let (dir, _) = workspace()?;
    for (paths, base) in [
        ("exclude = []", "package"),
        ("include = ['src/**/*.rs']", "workspace"),
    ] {
        fs::write(
            dir.path().join("web-doctor.toml"),
            format!("[paths]\n{paths}"),
        )?;
        let output = Command::cargo_bin("cargo-axum-doctor")?
            .current_dir(dir.path())
            .args(["inspect", "config", "--offline"])
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout)?;
        assert!(stdout.contains("paths.include: [src/**/*.rs]"), "{stdout}");
        assert!(
            stdout.contains(&format!("paths.include_base: {base}")),
            "{stdout}"
        );
    }
    Ok(())
}

#[test]
fn check_and_ci_warn_only_about_empty_selected_packages_on_stderr() -> TestResult {
    let (dir, _) = workspace()?;
    fs::write(
        dir.path().join("web-doctor.toml"),
        "[paths]\ninclude = ['src/**/*.rs']",
    )?;
    for command in ["check", "ci"] {
        let output = Command::cargo_bin("cargo-axum-doctor")?
            .current_dir(dir.path())
            .args([command, "--offline", "--format", "json", "--fail-on", "off"])
            .output()?;
        let stderr = String::from_utf8(output.stderr)?;
        assert!(output.status.success(), "{stderr}");
        let report: JsonReport = serde_json::from_slice(&output.stdout)?;
        assert!(report.diagnostics.iter().any(|d| d.id == "AXD4004"));
        let warnings = stderr
            .lines()
            .filter(|line| line.contains("0 source files"))
            .collect::<Vec<_>>();
        assert_eq!(warnings.len(), 2, "{command}: {stderr}");
        for name in ["api", "child"] {
            assert!(warnings.iter().any(|line| line.contains(name)), "{stderr}");
        }
    }
    Ok(())
}
