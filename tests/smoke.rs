use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::config::{DoctorConfig, RuleSeverity};
use axum_doctor::route_index::canonicalize_route;
use axum_doctor::{run, version, CheckOptions, FailOn, OutputFormat, Profile};
use camino::Utf8PathBuf;

#[test]
fn exposes_package_version() {
    assert_eq!(version(), "0.0.1");
}

#[test]
fn canonicalizes_axum_routes() {
    assert_eq!(canonicalize_route("/users/{id}"), "/users/{}");
    assert_eq!(canonicalize_route("/users/:user_id"), "/users/{}");
    assert_eq!(canonicalize_route("/files/*path"), "/files/{*}");
}

#[test]
fn config_supports_rule_shortcuts() -> Result<(), Box<dyn std::error::Error>> {
    let config: DoctorConfig = toml::from_str(
        r#"
version = 1

[rules]
AXD3005 = "off"
"#,
    )?;

    let rule = config
        .rules
        .get("AXD3005")
        .ok_or("AXD3005 rule override missing")?;
    assert_eq!(rule.severity, Some(RuleSeverity::Off));
    assert_eq!(rule.enabled, Some(false));
    Ok(())
}

#[test]
fn reports_no_axum_workspace() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("no_axum")?;
    let report = run(&CheckOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..CheckOptions::default()
    })?;

    assert!(report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.id == "AXD0001"));
    assert!(!report.has_failures(FailOn::Error));
    Ok(())
}

#[test]
fn cli_json_reports_axum_findings() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("cli_smoke_axum_findings")?;
    let manifest = fixture.path().join("Cargo.toml");

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--format")
        .arg("json")
        .output()?;

    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout)?;
    let value: serde_json::Value = serde_json::from_str(&stdout)?;
    let ids = value["diagnostics"]
        .as_array()
        .ok_or("diagnostics should be an array")?
        .iter()
        .filter_map(|diagnostic| diagnostic["id"].as_str())
        .collect::<Vec<_>>();

    assert!(ids.contains(&"AXD3005"));
    assert!(ids.contains(&"AXD2003"));
    assert!(ids.contains(&"AXD6001"));
    assert!(ids.contains(&"AXD7002"));
    Ok(())
}

fn copy_fixture(name: &str) -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let destination = tempfile::tempdir()?;
    copy_dir(&source, destination.path())?;
    Ok(destination)
}

fn copy_dir(source: &Path, destination: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let source_path = entry.path();
        if entry.file_name() == "target" {
            continue;
        }

        let destination_path = destination.join(entry.file_name());
        if source_path.is_dir() {
            copy_dir(&source_path, &destination_path)?;
        } else if source_path.is_file() {
            fs::copy(&source_path, &destination_path)?;
        }
    }
    Ok(())
}

fn path(path: std::path::PathBuf) -> Result<Utf8PathBuf, Box<dyn std::error::Error>> {
    Utf8PathBuf::from_path_buf(path)
        .map_err(|path| format!("path is not UTF-8: {}", path.display()).into())
}
