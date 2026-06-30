use std::fs;

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::config::{DoctorConfig, RuleSeverity};
use axum_doctor::route_index::canonicalize_route;
use axum_doctor::{run, version, CheckOptions, FailOn, OutputFormat, Profile};
use tempfile::tempdir;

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
    let fixture = tempdir()?;
    fs::write(
        fixture.path().join("Cargo.toml"),
        r#"
[package]
name = "plain-rust"
version = "0.1.0"
edition = "2021"
"#,
    )?;
    fs::create_dir(fixture.path().join("src"))?;
    fs::write(
        fixture.path().join("src/lib.rs"),
        "pub fn value() -> u8 { 1 }\n",
    )?;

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
    let fixture = tempdir()?;
    write_axum_fixture(&fixture)?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(fixture.path().join("Cargo.toml"))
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

fn write_axum_fixture(dir: &tempfile::TempDir) -> Result<(), Box<dyn std::error::Error>> {
    fs::write(
        dir.path().join("Cargo.toml"),
        r#"
[package]
name = "fixture-api"
version = "0.1.0"
edition = "2021"

[dependencies]
axum = "0.8"
reqwest = "0.12"
sqlx = "0.8"
tokio = "1"
tower-http = "0.6"
"#,
    )?;
    fs::create_dir(dir.path().join("src"))?;
    fs::write(
        dir.path().join("src/main.rs"),
        r#"
use axum::{routing::{get, post}, Router};
use tower_http::cors::CorsLayer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = Router::new()
        .route("/users/:id", get(show_user))
        .route("/users/{user_id}", get(show_user))
        .route("/users", post(create_user))
        .layer(CorsLayer::permissive());
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn show_user() -> String {
    "ok".to_string()
}

async fn create_user() -> String {
    let _client = reqwest::Client::new();
    let _secret = std::env::var("JWT_SECRET").unwrap();
    "ok".to_string()
}
"#,
    )?;
    Ok(())
}

fn path(path: std::path::PathBuf) -> Result<camino::Utf8PathBuf, Box<dyn std::error::Error>> {
    camino::Utf8PathBuf::from_path_buf(path)
        .map_err(|path| format!("path is not UTF-8: {}", path.display()).into())
}
