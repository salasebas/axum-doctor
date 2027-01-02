use std::path::Path;
use std::{env, fs};

use assert_cmd::cargo::{cargo_bin, cargo_bin_cmd};
use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;
use web_doctor_core::{JsonDiagnostic, JsonReport, SourceSpan};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn axum_project() -> TestResult<TempDir> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        r#"[package]
name = "sample-app"
version = "0.1.0"
edition = "2021"

[dependencies]
axum = "0.8"

[workspace]
"#,
    )?;
    fs::write(
        root.join("Cargo.lock"),
        r#"version = 4

[[package]]
name = "axum"
version = "0.8.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "sample-app"
version = "0.1.0"
dependencies = [
 "axum",
]
"#,
    )?;
    fs::write(
        root.join("src/lib.rs"),
        r#"use axum::{routing::get, Router};

fn app() -> Router {
    Router::new()
        .route("/users/{id}", get(user))
        .route("/users/{name}", get(user))
}

async fn user() {}
"#,
    )?;
    Ok(project)
}

/// Replaces axum with an unlocked local package, which Cargo can resolve without a registry.
fn use_local_axum(root: &Path) -> TestResult {
    let manifest = fs::read_to_string(root.join("Cargo.toml"))?;
    fs::write(
        root.join("Cargo.toml"),
        manifest.replace(r#"axum = "0.8""#, r#"axum = { path = "axum" }"#),
    )?;
    fs::create_dir_all(root.join("axum/src"))?;
    fs::write(
        root.join("axum/Cargo.toml"),
        "[package]\nname = 'axum'\nversion = '0.8.0'\nedition = '2021'\n",
    )?;
    fs::write(root.join("axum/src/lib.rs"), "")?;
    Ok(fs::remove_file(root.join("Cargo.lock"))?)
}

#[test]
fn scan_manifest_tracks_sources_without_changing_the_report() -> TestResult {
    let project = axum_project()?;
    let root = project.path();
    let scan = || -> TestResult<Vec<Value>> {
        let check = cargo_bin_cmd!("cargo-web-doctor")
            .current_dir(root)
            .args(["check", "--offline", "--format", "json", "--fail-on", "off"])
            .args(["--output", "report.json", "--benchmark"])
            .assert()
            .success();
        let measurement: Value = serde_json::from_slice(&check.get_output().stdout)?;
        assert!(measurement["analysis_ns"].as_u64().is_some_and(|ns| ns > 0));
        Ok(serde_json::from_value(measurement["files"].clone())?)
    };
    let files = scan()?;
    let report: JsonReport = serde_json::from_slice(&fs::read(root.join("report.json"))?)?;
    assert!(!report.diagnostics.is_empty());
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["package"], "sample-app");
    assert_eq!(files[0]["real_path"], "src/lib.rs");
    fs::write(root.join("src/lib.rs"), "pub fn changed() {}")?;
    let changed = scan()?;
    assert_eq!(changed.len(), 1);
    assert_ne!(files[0]["content_hash"], changed[0]["content_hash"]);
    Ok(())
}

fn check_handler(project: &TempDir, body: &str, args: &[&str]) -> TestResult<JsonReport> {
    fs::write(
        project.path().join("web-doctor.toml"),
        "[rules]\nAXD6001.enabled = true\nAXD7002.enabled = true\nAXD8002.enabled = true\n",
    )?;
    fs::write(
        project.path().join("src/lib.rs"),
        format!(
            r#"use axum::{{Router, routing::get}};

pub fn router() -> Router {{
    Router::new().route("/ok", get(home))
}}

pub async fn home() -> &'static str {{
    {body}
}}
"#
        ),
    )?;
    let check = cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(project.path())
        .args(["check", "--offline", "--profile", "prod"])
        .args(["--format", "json", "--fail-on", "off"])
        .args(args)
        .assert()
        .success();
    Ok(serde_json::from_slice(&check.get_output().stdout)?)
}

fn handler_findings(report: &JsonReport) -> Vec<&JsonDiagnostic> {
    let ids = [
        "AXD5002", "AXD6001", "AXD7002", "AXD8002", "AXD8003", "AXD8004",
    ];
    report
        .diagnostics
        .iter()
        .filter(|d| ids.contains(&d.id.as_str()))
        .collect()
}

#[test]
fn handler_checks_ignore_string_contents_and_locate_the_real_placeholder() -> TestResult {
    let project = axum_project()?;
    let text = r#""todo!() .unwrap() panic!( Client::new()""#;
    let report = check_handler(&project, text, &[])?;
    let findings = handler_findings(&report);
    assert!(findings.is_empty(), "{findings:?}");

    let report = check_handler(&project, r#"todo!("later")"#, &[])?;
    let findings = handler_findings(&report);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].id, "AXD8003");
    assert_eq!(findings[0].span, Some(SourceSpan::new("src/lib.rs", 8, 5)));
    Ok(())
}

#[test]
fn moved_handler_panic_matches_the_previous_baseline() -> TestResult {
    let project = axum_project()?;
    let body = r#"panic!("oops")"#;
    let report = check_handler(&project, body, &[])?;
    let findings = handler_findings(&report);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].id, "AXD8004");
    assert_eq!(findings[0].span, Some(SourceSpan::new("src/lib.rs", 8, 5)));

    fs::write(
        project.path().join("baseline.json"),
        r#"{"version":1,"created_at":"unix:0","tool_version":"0.0.1",
            "items":[{"rule_id":"AXD8004",
            "fingerprint":"AXD8004:sample-app:src/lib.rs:symbol-home:panic-in-handler-or-service"}]}"#,
    )?;
    let shifted = check_handler(
        &project,
        &format!("\n    {body}"),
        &["--baseline", "baseline.json"],
    )?;
    assert_eq!(shifted.summary.baseline_ignored, 1);
    assert_eq!(shifted.summary.baseline_stale, 0);
    assert!(handler_findings(&shifted).is_empty());

    let added = check_handler(
        &project,
        r#"if false { panic!("oops"); } panic!("new")"#,
        &["--baseline", "baseline.json"],
    )?;
    let findings = handler_findings(&added);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].id, "AXD8004");
    assert_eq!(findings[0].span, Some(SourceSpan::new("src/lib.rs", 8, 34)));
    Ok(())
}

#[test]
fn binary_identifies_itself_in_help_and_version() -> TestResult {
    cargo_bin_cmd!("cargo-web-doctor")
        .arg("--version")
        .assert()
        .success()
        .stdout(concat!(
            "cargo-web-doctor ",
            env!("CARGO_PKG_VERSION"),
            "\n"
        ));
    let help = cargo_bin_cmd!("cargo-web-doctor")
        .arg("--help")
        .assert()
        .success();
    assert!(std::str::from_utf8(&help.get_output().stdout)?.contains("Usage: cargo web-doctor"));
    Ok(())
}

#[test]
fn cargo_runs_axum_checks_by_default_and_preserves_diff_metadata() -> TestResult {
    let project = axum_project()?;
    let bin_dir = cargo_bin!("cargo-web-doctor")
        .parent()
        .ok_or("missing bin directory")?;
    let path = env::var_os("PATH").unwrap_or_default();
    let path = env::join_paths(std::iter::once(bin_dir.to_owned()).chain(env::split_paths(&path)))?;
    let check = Command::new(env!("CARGO"))
        .current_dir(project.path())
        .env("CARGO_HOME", project.path().join(".cargo"))
        .env("PATH", path)
        .args([
            "web-doctor",
            "--offline",
            "--format",
            "json",
            "--fail-on",
            "error",
        ])
        .assert()
        .code(1);
    let report: Value = serde_json::from_slice(&check.get_output().stdout)?;
    assert_eq!(report["tool"]["name"], "cargo-web-doctor");
    assert_eq!(report["tool"]["version"], env!("CARGO_PKG_VERSION"));
    let diagnostics = report["diagnostics"]
        .as_array()
        .ok_or("missing diagnostics")?;
    assert!(diagnostics
        .iter()
        .any(|finding| finding["id"] == "AXD2003" && finding["package"] == "sample-app"));

    fs::write(project.path().join("base.json"), &check.get_output().stdout)?;
    let check = cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(project.path())
        .args([
            "check",
            "--offline",
            "--format",
            "json",
            "--introduced-only",
            "--base-report",
            "base.json",
        ])
        .assert()
        .success();
    let diff: Value = serde_json::from_slice(&check.get_output().stdout)?;
    assert_eq!(diff["mode"], "introduced-only");
    assert_eq!(
        diff["diff"]["unchanged_diagnostic_count"],
        diagnostics.len()
    );
    assert_eq!(diff["diff"]["introduced_diagnostic_count"], 0);
    Ok(())
}

#[test]
fn ci_reports_an_inspected_route_in_sarif() -> TestResult {
    let project = axum_project()?;
    use_local_axum(project.path())?;
    let cargo_home = project.path().join(".cargo");
    let routes = cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(project.path())
        .env("CARGO_HOME", &cargo_home)
        .args(["inspect", "routes", "--offline"])
        .assert()
        .success();
    assert!(std::str::from_utf8(&routes.get_output().stdout)?.contains("/users/{id}"));

    let ci = cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(project.path())
        .env("CARGO_HOME", &cargo_home)
        .env_remove("WEB_DOCTOR_FAIL_ON")
        .env_remove("AXUM_DOCTOR_FAIL_ON")
        .args(["ci", "--offline", "--format", "sarif"])
        .assert()
        .code(1);
    let report: Value = serde_json::from_slice(&ci.get_output().stdout)?;
    let run = &report["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "cargo-web-doctor");
    let results = run["results"].as_array().ok_or("missing SARIF results")?;
    assert!(results.iter().any(|result| result["ruleId"] == "AXD2003"
        && result["partialFingerprints"]["webDoctorFingerprint"].is_string()));
    Ok(())
}

#[test]
fn sarif_catalog_identifies_web_doctor_and_lists_axum_rules() -> TestResult {
    let rules = cargo_bin_cmd!("cargo-web-doctor")
        .args(["rules", "--format", "sarif"])
        .assert()
        .success();
    let catalog: Value = serde_json::from_slice(&rules.get_output().stdout)?;
    let driver = &catalog["runs"][0]["tool"]["driver"];
    assert_eq!(driver["name"], "cargo-web-doctor");
    let rules = driver["rules"].as_array().ok_or("missing SARIF rules")?;
    assert!(rules.iter().any(|rule| rule["id"] == "AXD2003"));
    Ok(())
}

#[test]
fn retired_overrides_warn_without_masking_active_errors() -> TestResult {
    let project = axum_project()?;
    fs::write(
        project.path().join("web-doctor.toml"),
        r#"[rules]
AXD11002 = "off"
[rules.AXD1001]
enabled = true
severity = "error"
"#,
    )?;
    fs::write(
        project.path().join("src/main.rs"),
        r#"#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind("localhost:0").await?;
    axum::serve(listener, axum::Router::new()).await
}"#,
    )?;
    let check = cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(project.path())
        .args([
            "check",
            "--offline",
            "--profile",
            "prod",
            "--fail-on",
            "error",
            "--format",
            "json",
        ])
        .assert()
        .code(1);
    let stderr = std::str::from_utf8(&check.get_output().stderr)?;
    for id in ["AXD11002", "AXD1001"] {
        assert_eq!(stderr.matches(id).count(), 1, "{stderr}");
    }
    let report: Value = serde_json::from_slice(&check.get_output().stdout)?;
    let diagnostics = report["diagnostics"]
        .as_array()
        .ok_or("missing diagnostics")?;
    assert!(diagnostics.iter().any(|d| d["id"] == "AXD2003"));
    assert!(!diagnostics.iter().any(|d| d["id"] == "AXD1001"));
    Ok(())
}

#[test]
fn stale_baseline_hint_uses_web_doctor() -> TestResult {
    let project = axum_project()?;
    fs::write(
        project.path().join("axum-doctor-baseline.json"),
        r#"{"version":1,"created_at":"unix:0","tool_version":"0.0.1",
            "items":[{"fingerprint":"removed","rule_id":"AXD2003"}]}"#,
    )?;
    let check = cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(project.path())
        .args([
            "--offline",
            "--format",
            "human",
            "--fail-on",
            "off",
            "--baseline",
            "axum-doctor-baseline.json",
        ])
        .assert()
        .success();
    let output = std::str::from_utf8(&check.get_output().stdout)?;
    assert!(output.starts_with("web-doctor "));
    assert!(output.contains("hint: run cargo web-doctor baseline --prune"));
    Ok(())
}

#[test]
fn init_generates_web_doctor_config_and_workflow() -> TestResult {
    let project = axum_project()?;
    fs::remove_file(project.path().join("Cargo.lock"))?;
    cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(project.path())
        .env("CARGO_NET_OFFLINE", "true")
        .args(["init", "--github-action"])
        .assert()
        .success();
    assert!(project.path().join("web-doctor.toml").is_file());
    assert!(!project.path().join("Cargo.lock").exists());
    let workflow = fs::read_to_string(project.path().join(".github/workflows/web-doctor.yml"))?;
    assert!(workflow.contains("cargo install web-doctor --locked"));
    assert!(workflow.contains("cargo web-doctor check --profile ci"));
    assert!(workflow.contains("sarif_file: web-doctor.sarif"));
    Ok(())
}

#[test]
fn init_from_member_writes_to_workspace_root_without_resolving_dependencies() -> TestResult {
    let project = tempfile::tempdir()?;
    let root = project.path();
    let member = root.join("app");
    fs::create_dir_all(member.join("src"))?;
    fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = ['app']\n")?;
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = 'app'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n",
    )?;
    fs::write(member.join("src/lib.rs"), "")?;

    cargo_bin_cmd!("cargo-web-doctor")
        .current_dir(member)
        .env("CARGO_HOME", root.join("empty-home"))
        .env("CARGO_NET_OFFLINE", "true")
        .args(["init", "--github-action"])
        .assert()
        .success();
    assert!(root.join("web-doctor.toml").is_file());
    assert!(root.join(".github/workflows/web-doctor.yml").is_file());
    assert!(!root.join("Cargo.lock").exists());
    Ok(())
}

#[test]
fn web_settings_precede_legacy_settings_and_cli_flags_win() -> TestResult {
    let project = axum_project()?;
    let root = project.path();
    fs::write(root.join("axum-doctor.toml"), "profile = 'dev'\n")?;
    let inspect = || {
        let mut command = cargo_bin_cmd!("cargo-web-doctor");
        command
            .current_dir(root)
            .env_remove("WEB_DOCTOR_PROFILE")
            .env_remove("AXUM_DOCTOR_PROFILE")
            .args(["inspect", "config", "--offline"]);
        command
    };
    let check_profile = |command: &mut Command, expected: &str| -> TestResult {
        let output = command.assert().success();
        let text = std::str::from_utf8(&output.get_output().stdout)?;
        assert!(text.contains(&format!("profile: {expected}\n")), "{text}");
        Ok(())
    };
    check_profile(&mut inspect(), "dev")?;
    fs::write(root.join("web-doctor.toml"), "profile = 'prod'\n")?;
    check_profile(&mut inspect(), "prod")?;
    let mut command = inspect();
    command
        .env("AXUM_DOCTOR_PROFILE", "dev")
        .env("WEB_DOCTOR_PROFILE", "ci");
    check_profile(&mut command, "ci")?;
    check_profile(command.args(["--profile", "prod"]), "prod")?;
    Ok(())
}

#[test]
fn closing_the_pipe_early_keeps_the_exit_code_without_a_panic() -> TestResult {
    let project = axum_project()?;
    for (args, code) in [
        (&["check", "--offline", "--fail-on", "error"][..], 1),
        (&["check", "--offline", "--fail-on", "off"], 0),
        (&["inspect", "routes", "--offline"], 0),
        (&["explain", "AXD1004"], 0),
    ] {
        let (reader, writer) = std::io::pipe()?;
        drop(reader);
        let output = std::process::Command::new(cargo_bin!("cargo-web-doctor"))
            .current_dir(project.path())
            .args(args)
            .stdout(writer)
            .output()?;
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        assert_eq!(String::from_utf8(output.stderr)?, "", "{args:?}");
    }
    Ok(())
}

#[test]
fn init_writes_every_file_after_both_streams_close() -> TestResult {
    let project = axum_project()?;
    let (reader, writer) = std::io::pipe()?;
    drop(reader);
    let status = std::process::Command::new(cargo_bin!("cargo-web-doctor"))
        .current_dir(project.path())
        .args(["init", "--github-action"])
        .stdout(writer.try_clone()?)
        .stderr(writer.try_clone()?)
        .status()?;
    assert_eq!(status.code(), Some(0));
    assert!(project
        .path()
        .join(".github/workflows/web-doctor.yml")
        .exists());

    let rerun = std::process::Command::new(cargo_bin!("cargo-web-doctor"))
        .current_dir(project.path())
        .arg("init")
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .status()?;
    assert_eq!(rerun.code(), Some(2));
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_fails_with_a_clear_message() -> TestResult {
    let output = std::process::Command::new(cargo_bin!("cargo-web-doctor"))
        .arg("rules")
        .stdout(fs::OpenOptions::new().write(true).open("/dev/full")?)
        .output()?;
    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8(output.stderr)?.starts_with("error: failed to write to stdout: "));
    Ok(())
}
