use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::CommandCargoExt;
#[cfg(feature = "unstable-api")]
use axum_doctor::unstable::{
    build_project_snapshot, render_report, HttpMethod, ModuleKind, ProjectSnapshot, RouteInfo,
    UnresolvedRouteReferenceKind,
};
use axum_doctor::{
    public_api_symbols, run_check, run_editor_check, version, Confidence, DoctorConfig, FailOn,
    FileOverlay, JsonReport, JsonScanMode, OutputFormat, Profile, RuleSeverity, ScanOptions,
};
use camino::Utf8PathBuf;

#[cfg(feature = "unstable-api")]
const HARD_CODED_SECRET_SENTINEL: &str = "AXUM_DOCTOR_TEST_SENTINEL_DO_NOT_USE";

#[test]
fn exposes_package_version() {
    assert_eq!(version(), env!("CARGO_PKG_VERSION"));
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
fn config_rejects_unsupported_version_with_path() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("minimal_ok")?;
    let manifest = fixture.path().join("Cargo.toml");
    let config = fixture.path().join("bad-version.toml");
    fs::write(&config, "version = 2\n")?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--config")
        .arg(&config)
        .output()?;

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("unsupported config version `2`"));
    assert!(stderr.contains("bad-version.toml"));
    Ok(())
}

#[test]
fn config_rejects_unknown_top_level_field_without_raw_toml(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("minimal_ok")?;
    let manifest = fixture.path().join("Cargo.toml");
    let config = fixture.path().join("bad-field.toml");
    fs::write(
        &config,
        r#"version = 1
mystery_token = "SHOULD_NOT_RENDER"
"#,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--config")
        .arg(&config)
        .output()?;

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("mystery_token"));
    assert!(stderr.contains("bad-field.toml"));
    assert!(!stderr.contains("SHOULD_NOT_RENDER"));
    Ok(())
}

#[test]
fn config_rejects_unknown_rule_id_without_axd0007() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("minimal_ok")?;
    let manifest = fixture.path().join("Cargo.toml");
    let config = fixture.path().join("bad-rule.toml");
    fs::write(
        &config,
        r#"version = 1

[rules]
AXD9999 = "warn"
"#,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--config")
        .arg(&config)
        .output()?;

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("unknown rule id `AXD9999`"));
    assert!(stderr.contains("bad-rule.toml"));
    assert!(!stderr.contains("AXD0007"));
    Ok(())
}

#[test]
fn config_rejects_reserved_sections() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("minimal_ok")?;
    let manifest = fixture.path().join("Cargo.toml");
    let extensions_config = fixture.path().join("reserved-extensions.toml");
    fs::write(
        &extensions_config,
        r#"version = 1

[extensions]
secret = "SHOULD_NOT_RENDER"
"#,
    )?;

    let extensions_output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--config")
        .arg(&extensions_config)
        .output()?;
    assert_eq!(extensions_output.status.code(), Some(2));
    let extensions_stderr = String::from_utf8(extensions_output.stderr)?;
    assert!(extensions_stderr.contains("reserved config section `[extensions]`"));
    assert!(!extensions_stderr.contains("SHOULD_NOT_RENDER"));

    let packages_config = fixture.path().join("package-overrides.toml");
    fs::write(
        &packages_config,
        r#"version = 1

[packages.api]
profile = "ci"
"#,
    )?;

    let packages_output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--config")
        .arg(&packages_config)
        .output()?;
    assert_eq!(packages_output.status.code(), Some(2));
    let packages_stderr = String::from_utf8(packages_output.stderr)?;
    assert!(packages_stderr.contains("package override config section `[packages]`"));
    Ok(())
}

#[test]
fn reports_no_axum_workspace() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("no_axum")?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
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
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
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
    assert_eq!(value["mode"].as_str(), Some("check"));
    assert!(value["diff"].is_null());
    let diagnostics = value["diagnostics"]
        .as_array()
        .ok_or("diagnostics should be an array")?;
    assert!(!diagnostics.is_empty());
    for diagnostic in diagnostics {
        assert!(diagnostic["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("AXD")));
        assert!(diagnostic["severity"].as_str().is_some());
        assert!(diagnostic["message"].as_str().is_some());
    }
    Ok(())
}

#[test]
fn introduced_only_cli_reports_fingerprints_missing_from_base_report(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("minimal_ok")?;
    enable_permissive_cors_rule(fixture.path())?;
    let manifest = fixture.path().join("Cargo.toml");
    let base_report = fixture.path().join("base-report.json");

    let base_output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--format")
        .arg("json")
        .output()?;
    assert!(
        base_output.status.success(),
        "base report command failed: {}",
        String::from_utf8_lossy(&base_output.stderr)
    );
    fs::write(&base_report, &base_output.stdout)?;

    let source = fixture.path().join("src/main.rs");
    let text = fs::read_to_string(&source)?
        .replace(
            "use axum::{routing::get, Router};",
            "use axum::{routing::get, Router};\nuse tower_http::cors::CorsLayer;",
        )
        .replace(
            ".fallback(not_found);",
            ".fallback(not_found)\n        .layer(CorsLayer::permissive());",
        );
    fs::write(&source, text)?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--format")
        .arg("json")
        .arg("--introduced-only")
        .arg("--base-report")
        .arg("base-report.json")
        .output()?;

    assert!(!output.status.success());
    let value = parse_json_stdout(output)?;
    assert_eq!(value["mode"].as_str(), Some("introduced-only"));
    assert!(value["diff"].is_object());
    assert!(value["diff"]["base"]
        .as_str()
        .is_some_and(|base| base.ends_with("base-report.json")));
    assert_eq!(
        value["diff"]["introduced_diagnostic_count"].as_u64(),
        Some(1)
    );
    assert_json_diagnostic_id(&value, "AXD3005")?;
    Ok(())
}

#[test]
fn output_format_uses_config_when_cli_format_absent() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        r#"version = 1

[output]
format = "json"

[rules.AXD6001]
enabled = true
"#,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env_remove("AXUM_DOCTOR_FORMAT")
        .output()?;

    assert!(!output.status.success());
    let value = parse_json_stdout(output)?;
    assert_json_diagnostic_id(&value, "AXD6001")?;
    Ok(())
}

#[test]
fn output_format_uses_env_when_cli_format_absent() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
    let manifest = fixture.path().join("Cargo.toml");

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env("AXUM_DOCTOR_FORMAT", "json")
        .output()?;

    assert!(!output.status.success());
    let value = parse_json_stdout(output)?;
    assert_json_diagnostic_id(&value, "AXD6001")?;
    Ok(())
}

#[test]
fn output_format_cli_human_overrides_config_and_env_json() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        r#"version = 1

[output]
format = "json"
"#,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--format")
        .arg("human")
        .env("AXUM_DOCTOR_FORMAT", "json")
        .output()?;

    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.starts_with("axum-doctor "));
    assert!(serde_json::from_str::<serde_json::Value>(&stdout).is_err());
    Ok(())
}

#[test]
fn fail_on_ci_profile_defaults_to_warn_when_not_explicit() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        r#"version = 1
profile = "ci"

[output]
format = "json"
"#,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env_remove("AXUM_DOCTOR_PROFILE")
        .env_remove("AXUM_DOCTOR_FAIL_ON")
        .env_remove("AXUM_DOCTOR_FORMAT")
        .output()?;

    assert!(!output.status.success());
    let value = parse_json_stdout(output)?;
    assert_eq!(value["profile"].as_str(), Some("ci"));
    assert_eq!(value["fail_on"].as_str(), Some("warn"));
    Ok(())
}

#[test]
fn fail_on_explicit_config_survives_ci_profile_default() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        r#"version = 1
profile = "ci"
fail_on = "error"

[output]
format = "json"
"#,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env_remove("AXUM_DOCTOR_PROFILE")
        .env_remove("AXUM_DOCTOR_FAIL_ON")
        .env_remove("AXUM_DOCTOR_FORMAT")
        .output()?;

    assert!(!output.status.success());
    let value = parse_json_stdout(output)?;
    assert_eq!(value["profile"].as_str(), Some("ci"));
    assert_eq!(value["fail_on"].as_str(), Some("error"));
    Ok(())
}

#[test]
fn fail_on_env_survives_ci_profile_default() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
    let manifest = fixture.path().join("Cargo.toml");

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env("AXUM_DOCTOR_PROFILE", "ci")
        .env("AXUM_DOCTOR_FAIL_ON", "error")
        .env("AXUM_DOCTOR_FORMAT", "json")
        .output()?;

    assert!(!output.status.success());
    let value = parse_json_stdout(output)?;
    assert_eq!(value["profile"].as_str(), Some("ci"));
    assert_eq!(value["fail_on"].as_str(), Some("error"));
    Ok(())
}

#[test]
fn max_warnings_zero_fails_on_one_warning() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        one_warning_max_warnings_config(0),
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env_remove("AXUM_DOCTOR_FORMAT")
        .output()?;

    assert!(!output.status.success());
    let value = parse_json_stdout(output)?;
    assert_eq!(value["summary"]["warn"].as_u64(), Some(1));
    assert_eq!(value["summary"]["error"].as_u64(), Some(0));
    assert_eq!(value["fail_on"].as_str(), Some("error"));
    Ok(())
}

#[test]
fn max_warnings_exact_count_passes() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        one_warning_max_warnings_config(1),
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env_remove("AXUM_DOCTOR_FORMAT")
        .output()?;

    assert!(
        output.status.success(),
        "max_warnings exact count should pass: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json_stdout(output)?;
    assert_eq!(value["summary"]["warn"].as_u64(), Some(1));
    assert_eq!(value["summary"]["error"].as_u64(), Some(0));
    assert_eq!(value["fail_on"].as_str(), Some("error"));
    Ok(())
}

#[test]
fn fail_on_cli_overrides_env_and_allows_findings() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("cli_smoke_axum_findings", "AXD6001")?;
    let manifest = fixture.path().join("Cargo.toml");

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--format")
        .arg("json")
        .arg("--fail-on")
        .arg("off")
        .env("AXUM_DOCTOR_FAIL_ON", "critical")
        .output()?;

    assert!(
        output.status.success(),
        "--fail-on off should allow findings: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json_stdout(output)?;
    assert_eq!(value["fail_on"].as_str(), Some("off"));
    assert_json_diagnostic_id(&value, "AXD6001")?;
    Ok(())
}

#[test]
fn max_warnings_cli_overrides_config_budget() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        one_warning_max_warnings_config(1),
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--max-warnings")
        .arg("0")
        .env_remove("AXUM_DOCTOR_FORMAT")
        .output()?;

    assert_eq!(output.status.code(), Some(1));
    let value = parse_json_stdout(output)?;
    assert_eq!(value["summary"]["warn"].as_u64(), Some(1));
    assert_eq!(value["summary"]["error"].as_u64(), Some(0));
    Ok(())
}

#[test]
fn include_low_confidence_cli_changes_exit_code() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        one_low_confidence_warning_config(),
    )?;

    let hidden = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .env_remove("AXUM_DOCTOR_INCLUDE_LOW_CONFIDENCE")
        .output()?;
    assert!(
        hidden.status.success(),
        "low-confidence finding should be filtered by default: {}",
        String::from_utf8_lossy(&hidden.stderr)
    );
    let hidden_value = parse_json_stdout(hidden)?;
    assert_eq!(hidden_value["summary"]["warn"].as_u64(), Some(0));

    let included = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--include-low-confidence")
        .env_remove("AXUM_DOCTOR_INCLUDE_LOW_CONFIDENCE")
        .output()?;
    assert_eq!(included.status.code(), Some(1));
    let included_value = parse_json_stdout(included)?;
    assert_eq!(included_value["summary"]["warn"].as_u64(), Some(1));
    assert_eq!(
        included_value["diagnostics"][0]["confidence"].as_str(),
        Some("low")
    );
    Ok(())
}

#[test]
fn show_suppressions_cli_surfaces_hidden_diagnostics() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("suppressed_hardcoded_secret", "AXD7003")?;
    let manifest = fixture.path().join("Cargo.toml");

    let hidden = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--format")
        .arg("json")
        .output()?;
    assert!(
        hidden.status.success(),
        "suppressed diagnostic should not fail by default: {}",
        String::from_utf8_lossy(&hidden.stderr)
    );
    let hidden_value = parse_json_stdout(hidden)?;
    assert_eq!(hidden_value["summary"]["suppressed"].as_u64(), Some(1));
    assert_eq!(
        hidden_value["diagnostics"].as_array().map(Vec::len),
        Some(0)
    );

    let shown = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--format")
        .arg("json")
        .arg("--show-suppressions")
        .output()?;
    assert_eq!(shown.status.code(), Some(1));
    let shown_value = parse_json_stdout(shown)?;
    assert_eq!(shown_value["summary"]["suppressed"].as_u64(), Some(1));
    assert_json_diagnostic_id(&shown_value, "AXD7003")?;
    Ok(())
}

#[test]
fn github_annotations_are_side_channel() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        one_warning_max_warnings_config(1),
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--github-annotations")
        .env_remove("AXUM_DOCTOR_FORMAT")
        .output()?;

    assert!(
        output.status.success(),
        "one warning within budget should pass: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let value: serde_json::Value = serde_json::from_str(&stdout)?;
    assert_json_diagnostic_id(&value, "AXD3005")?;
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("::warning "));
    assert!(stderr.contains("AXD3005"));
    Ok(())
}

#[test]
fn verbose_human_output_prints_stable_labels() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("minimal_ok")?;
    let manifest = fixture.path().join("Cargo.toml");

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--verbose")
        .output()?;

    assert!(
        output.status.success(),
        "minimal fixture should pass: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("verbose:"));
    assert!(stdout.contains("scan time:"));
    assert!(stdout.contains("packages selected:"));
    assert!(stdout.contains("source files scanned:"));
    assert!(stdout.contains("routes detected:"));
    assert!(stdout.contains("diagnostics emitted:"));
    Ok(())
}

#[test]
fn check_rejects_removed_deep_flag() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("check")
        .arg("--deep")
        .output()?;

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("--deep"));
    Ok(())
}

#[test]
fn baseline_requires_operation() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("baseline")
        .output()?;

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("--write"));
    assert!(stderr.contains("--check"));
    assert!(stderr.contains("--prune"));
    Ok(())
}

#[test]
fn inspect_rejects_output_flags() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("routes")
        .arg("--format")
        .arg("json")
        .output()?;

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("--format"));
    Ok(())
}

#[test]
fn inspect_public_api_lists_facade_symbols() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("public-api")
        .output()?;

    assert!(
        output.status.success(),
        "inspect public-api failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let symbols = stdout.lines().collect::<Vec<_>>();
    assert_eq!(symbols, public_api_symbols());
    assert!(stdout.contains("run_check"));
    assert!(stdout.contains("run_editor_check"));
    assert!(stdout.contains("run_cli"));
    assert!(stdout.contains("ScanOptions"));
    assert!(stdout.contains("JsonReport"));
    assert!(!stdout.contains("unstable"));
    assert!(!stdout.contains("SourceFile"));
    assert!(!stdout.contains("SourceIndex"));
    assert!(!stdout.contains("build_project_snapshot"));
    assert!(!stdout.contains("route_index"));
    Ok(())
}

#[test]
fn inspect_config_prints_effective_config() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let manifest = fixture.path().join("Cargo.toml");
    let config = fixture.path().join("axum-doctor.toml");
    fs::write(
        &config,
        r#"version = 1
profile = "prod"
include_low_confidence = true
max_warnings = 3

[paths]
include = ["src/main.rs"]
exclude = ["target/**", "generated/**"]

[baseline]
enabled = true
file = "config/baseline.json"

[rules.AXD3005]
enabled = false
severity = "off"
confidence = "low"
"#,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("config")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--profile")
        .arg("ci")
        .output()?;

    assert!(
        output.status.success(),
        "inspect config failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains(&format!("origin: {}", config.display())));
    assert!(stdout.contains("profile: ci"));
    assert!(stdout.contains("fail_on: warn"));
    assert!(stdout.contains("include_low_confidence: true"));
    assert!(stdout.contains("max_warnings: 3"));
    assert!(stdout.contains("paths.include: [src/main.rs]"));
    assert!(stdout.contains("paths.exclude: [target/**, generated/**]"));
    assert!(stdout.contains("baseline.enabled: true"));
    assert!(stdout.contains(&format!(
        "baseline.file: {}",
        fixture.path().join("config/baseline.json").display()
    )));
    assert!(stdout.contains("AXD3005: enabled=false severity=off confidence=low"));
    Ok(())
}

#[test]
fn rules_sarif_outputs_rule_catalog() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("rules")
        .arg("--format")
        .arg("sarif")
        .output()?;

    assert!(
        output.status.success(),
        "rules --format sarif failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["version"].as_str(), Some("2.1.0"));

    let run = value["runs"]
        .as_array()
        .and_then(|runs| runs.first())
        .ok_or("SARIF should contain one run")?;
    let results = run["results"]
        .as_array()
        .ok_or("SARIF catalog results should be an array")?;
    assert!(results.is_empty());

    let rules = run["tool"]["driver"]["rules"]
        .as_array()
        .ok_or("SARIF catalog rules should be an array")?;
    let mut ids = BTreeSet::new();
    for rule in rules {
        let id = rule["id"].as_str().ok_or("rule id should be a string")?;
        assert!(ids.insert(id), "duplicate SARIF rule id {id}");
    }
    assert!(ids.contains("AXD3005"));
    let cors_rule = rules
        .iter()
        .find(|rule| rule["id"].as_str() == Some("AXD3005"))
        .ok_or("AXD3005 SARIF rule missing")?;
    assert_eq!(
        cors_rule["helpUri"].as_str(),
        Some("https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/rules/AXD3005.md")
    );
    Ok(())
}

#[test]
#[cfg(feature = "unstable-api")]
fn ast_route_extraction_resolves_handlers_and_ignores_text(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("ast_route_extraction")?;
    let manifest = path(fixture.path().join("Cargo.toml"))?;
    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(manifest.clone()),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    assert_eq!(snapshot.route_index.routes.len(), 7);
    assert!(!snapshot
        .route_index
        .routes
        .iter()
        .any(|route| route.path == "/from-string" || route.path == "/from-comment"));

    let qualified = find_route(&snapshot, HttpMethod::Post, "/qualified")?;
    assert_eq!(qualified.handler_name.as_deref(), Some("create"));
    assert_eq!(
        qualified.handler_qualified_path.as_deref(),
        Some("handlers::create")
    );
    assert_eq!(qualified.confidence, Confidence::High);

    let chained_get = find_route(&snapshot, HttpMethod::Get, "/chained")?;
    assert_eq!(
        chained_get.handler_qualified_path.as_deref(),
        Some("handlers::list")
    );

    let chained_post = find_route(&snapshot, HttpMethod::Post, "/chained")?;
    assert_eq!(
        chained_post.handler_qualified_path.as_deref(),
        Some("handlers::create")
    );

    let self_delete = find_route(&snapshot, HttpMethod::Delete, "/self-delete")?;
    assert_eq!(
        self_delete.handler_qualified_path.as_deref(),
        Some("destroy")
    );

    let duplicate_name = find_route(&snapshot, HttpMethod::Get, "/duplicate-name")?;
    assert_eq!(
        duplicate_name.handler_qualified_path.as_deref(),
        Some("duplicate_b::shared")
    );

    let shared_handlers = snapshot
        .source_index
        .files
        .iter()
        .flat_map(|file| &file.functions)
        .filter(|function| function.name == "shared")
        .map(|function| (function.module_path.join("::"), function.is_handler))
        .collect::<Vec<_>>();
    assert!(shared_handlers.contains(&(String::from("duplicate_a"), false)));
    assert!(shared_handlers.contains(&(String::from("duplicate_b"), true)));

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("routes")
        .arg("--manifest-path")
        .arg(manifest.as_str())
        .output()?;
    assert!(
        output.status.success(),
        "inspect routes failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.lines().any(|line| {
        line.contains("POST")
            && line.contains("/qualified")
            && line.contains("handlers::create")
            && line.contains("confidence=High")
    }));
    assert!(!stdout.contains("/from-string"));
    assert!(!stdout.contains("/from-comment"));

    Ok(())
}

#[test]
#[cfg(feature = "unstable-api")]
fn module_index_resolves_imports_reexports_and_duplicate_handlers(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("module_resolution")?;
    let manifest = path(fixture.path().join("Cargo.toml"))?;
    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(manifest.clone()),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    assert_eq!(snapshot.route_index.routes.len(), 6);

    let users_get = find_route(&snapshot, HttpMethod::Get, "/users")?;
    assert_eq!(
        users_get.handler_qualified_path.as_deref(),
        Some("api::users::list")
    );
    assert_eq!(users_get.confidence, Confidence::High);

    let users_post = find_route(&snapshot, HttpMethod::Post, "/users")?;
    assert_eq!(
        users_post.handler_qualified_path.as_deref(),
        Some("api::users::create")
    );
    assert_eq!(users_post.confidence, Confidence::High);

    let detail = find_route(&snapshot, HttpMethod::Get, "/detail")?;
    assert_eq!(
        detail.handler_qualified_path.as_deref(),
        Some("api::users::detail")
    );

    let nested = find_route(&snapshot, HttpMethod::Get, "/nested")?;
    assert_eq!(
        nested.handler_qualified_path.as_deref(),
        Some("api::users::nested::health")
    );

    let status = find_route(&snapshot, HttpMethod::Get, "/status")?;
    assert_eq!(
        status.handler_qualified_path.as_deref(),
        Some("api::v1::status")
    );

    let fallback = snapshot
        .route_index
        .routers
        .iter()
        .flat_map(|router| &router.fallbacks)
        .find(|fallback| fallback.handler_qualified_path.as_deref() == Some("direct::fallback"))
        .ok_or("direct::fallback should be resolved through a pub use")?;
    assert_eq!(fallback.confidence, Confidence::High);

    let main_file = snapshot
        .source_index
        .files
        .iter()
        .find(|file| file.relative_path.as_str() == "src/main.rs")
        .ok_or("src/main.rs missing from source index")?;
    assert!(main_file
        .modules
        .iter()
        .any(|module| module.name == "api" && module.kind == ModuleKind::FileBacked));
    assert!(main_file.uses.iter().any(|import| {
        import.alias == "imported_list"
            && import
                .target
                .iter()
                .map(String::as_str)
                .eq(["crate", "api", "list_users"])
    }));

    let handler_flags = snapshot
        .source_index
        .files
        .iter()
        .flat_map(|file| &file.functions)
        .filter(|function| function.name == "list")
        .map(|function| (function.module_path.join("::"), function.is_handler))
        .collect::<Vec<_>>();
    assert!(handler_flags.contains(&(String::from("api::users"), true)));
    assert!(handler_flags.contains(&(String::from("direct"), false)));

    let modules_output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("modules")
        .arg("--manifest-path")
        .arg(manifest.as_str())
        .output()?;
    assert!(
        modules_output.status.success(),
        "inspect modules failed: {}",
        String::from_utf8_lossy(&modules_output.stderr)
    );
    let modules_stdout = String::from_utf8(modules_output.stdout)?;
    assert!(modules_stdout.contains("api::users"));
    assert!(modules_stdout.contains("target=crate::api::list_users"));
    assert!(modules_stdout.contains("visibility=pub"));

    let routes_output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("routes")
        .arg("--manifest-path")
        .arg(manifest.as_str())
        .output()?;
    assert!(
        routes_output.status.success(),
        "inspect routes failed: {}",
        String::from_utf8_lossy(&routes_output.stderr)
    );
    let routes_stdout = String::from_utf8(routes_output.stdout)?;
    assert!(routes_stdout.contains("/detail"));
    assert!(routes_stdout.contains("api::users::detail"));
    assert!(routes_stdout.contains("api::users::nested::health"));
    Ok(())
}

#[test]
#[cfg(feature = "unstable-api")]
fn scanner_accepts_in_memory_file_overlays() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("module_resolution")?;
    let manifest = path(fixture.path().join("Cargo.toml"))?;
    let source = fs::read_to_string(fixture.path().join("src/main.rs"))?;
    let overlaid_source = source.replace("/detail", "/profile");

    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(manifest),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        overlays: vec![FileOverlay::new(
            Utf8PathBuf::from("src/main.rs"),
            overlaid_source,
            "editor-42",
        )],
        ..ScanOptions::default()
    })?;

    find_route(&snapshot, HttpMethod::Get, "/profile")?;
    assert!(!snapshot
        .route_index
        .routes
        .iter()
        .any(|route| route.path == "/detail"));

    let source_file = snapshot
        .source_index
        .files
        .iter()
        .find(|file| file.relative_path.as_str() == "src/main.rs")
        .ok_or("src/main.rs missing from source index")?;
    assert_eq!(source_file.overlay_version.as_deref(), Some("editor-42"));
    assert!(!source_file.content_hash.is_empty());

    let file_cache_key = snapshot
        .cache_key
        .files
        .iter()
        .find(|key| key.path.as_str() == "src/main.rs")
        .ok_or("src/main.rs missing from cache key")?;
    assert_eq!(file_cache_key.overlay_version.as_deref(), Some("editor-42"));
    assert_eq!(snapshot.cache_key.graph_version, "5");
    assert!(!snapshot.cache_key.config_hash.is_empty());
    assert!(!snapshot.cache_key.cargo_metadata_hash.is_empty());
    Ok(())
}

#[cfg(feature = "unstable-api")]
#[test]
fn scanner_ignores_absolute_overlays_outside_package_root() -> Result<(), Box<dyn std::error::Error>>
{
    let workspace = tempfile::tempdir()?;
    write_basic_workspace(workspace.path())?;
    let outside = tempfile::tempdir()?;
    let manifest = path(workspace.path().join("Cargo.toml"))?;

    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(manifest),
        workspace: true,
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        overlays: vec![FileOverlay::new(
            path(outside.path().join("outside.rs"))?,
            "pub fn outside_overlay_marker() {}",
            "editor-outside",
        )],
        ..ScanOptions::default()
    })?;

    assert!(!snapshot.source_index.files.iter().any(|file| {
        file.overlay_version.as_deref() == Some("editor-outside")
            || file.text.contains("outside_overlay_marker")
    }));
    Ok(())
}

#[cfg(all(unix, feature = "unstable-api"))]
#[test]
fn scanner_skips_rust_symlink_targets_outside_workspace() -> Result<(), Box<dyn std::error::Error>>
{
    let workspace = tempfile::tempdir()?;
    write_basic_workspace(workspace.path())?;
    let outside = tempfile::tempdir()?;
    let outside_source = outside.path().join("outside.rs");
    fs::write(&outside_source, "pub fn outside_secret_marker() {}\n")?;
    std::os::unix::fs::symlink(
        &outside_source,
        workspace.path().join("src/outside_link.rs"),
    )?;

    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(path(workspace.path().join("Cargo.toml"))?),
        workspace: true,
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    assert!(snapshot
        .source_index
        .files
        .iter()
        .any(|file| file.relative_path.as_str() == "src/main.rs"));
    assert!(!snapshot.source_index.files.iter().any(|file| {
        file.scanned_path == "src/outside_link.rs" || file.text.contains("outside_secret_marker")
    }));
    Ok(())
}

#[cfg(all(unix, feature = "unstable-api"))]
#[test]
fn scanner_reads_symlink_targets_inside_workspace() -> Result<(), Box<dyn std::error::Error>> {
    let workspace = tempfile::tempdir()?;
    write_basic_workspace(workspace.path())?;
    let inside_source = workspace.path().join("src/inside.rs");
    fs::write(&inside_source, "pub fn inside_workspace_marker() {}\n")?;
    std::os::unix::fs::symlink(&inside_source, workspace.path().join("src/inside_link.rs"))?;

    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(path(workspace.path().join("Cargo.toml"))?),
        workspace: true,
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    let linked_file = snapshot
        .source_index
        .files
        .iter()
        .find(|file| file.scanned_path == "src/inside_link.rs")
        .ok_or("inside-workspace symlink was not scanned")?;
    assert_eq!(linked_file.relative_path, "src/inside.rs");
    assert!(linked_file.text.contains("inside_workspace_marker"));
    Ok(())
}

#[test]
fn editor_check_uses_overlays_and_reports_editor_json_mode(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("minimal_ok")?;
    enable_permissive_cors_rule(fixture.path())?;
    let manifest = path(fixture.path().join("Cargo.toml"))?;
    let source = fs::read_to_string(fixture.path().join("src/main.rs"))?;
    let overlaid_source = source
        .replace(
            "use axum::{routing::get, Router};",
            "use axum::{routing::get, Router};\nuse tower_http::cors::CorsLayer;",
        )
        .replace(
            ".fallback(not_found);",
            ".fallback(not_found)\n        .layer(CorsLayer::permissive());",
        );

    let report = run_editor_check(
        &ScanOptions {
            manifest_path: Some(manifest),
            format: Some(OutputFormat::Json),
            profile: Some(Profile::Prod),
            ..ScanOptions::default()
        },
        vec![FileOverlay::new(
            Utf8PathBuf::from("src/main.rs"),
            overlaid_source,
            "editor-99",
        )],
    )?;
    let json = JsonReport::from(&report);

    assert_eq!(json.mode, JsonScanMode::Editor);
    assert!(json.diff.is_none());
    assert!(report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.id == "AXD3005"));
    Ok(())
}

#[test]
fn cors_credentials_diagnostic_has_token_range() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("existing_rule_positive_matrix")?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    let diagnostic = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.id == "AXD3006")
        .ok_or("AXD3006 diagnostic missing")?;
    let span = diagnostic.span.as_ref().ok_or("AXD3006 span missing")?;
    let range = diagnostic.range.as_ref().ok_or("AXD3006 range missing")?;

    assert_eq!(range.file, span.file);
    assert_eq!(range.start.line, span.line);
    assert_eq!(range.start.column, span.column);
    assert_eq!(range.end.line, range.start.line);
    assert!(range.end.column > range.start.column);
    assert_eq!(
        range.end.column - range.start.column,
        "allow_credentials(true)".len()
    );
    assert_eq!(range.fact.as_deref(), Some("allow_credentials(true)"));
    Ok(())
}

#[cfg(all(unix, feature = "unstable-api"))]
#[test]
fn scanner_ignores_overlay_for_symlink_escape() -> Result<(), Box<dyn std::error::Error>> {
    let workspace = tempfile::tempdir()?;
    write_basic_workspace(workspace.path())?;
    let outside = tempfile::tempdir()?;
    let outside_source = outside.path().join("outside.rs");
    fs::write(&outside_source, "pub fn outside_overlay_target() {}\n")?;
    let link_path = workspace.path().join("src/overlay_link.rs");
    std::os::unix::fs::symlink(&outside_source, &link_path)?;

    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(path(workspace.path().join("Cargo.toml"))?),
        workspace: true,
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        overlays: vec![FileOverlay::new(
            path(link_path)?,
            "pub fn overlay_escape_marker() {}",
            "editor-escape",
        )],
        ..ScanOptions::default()
    })?;

    assert!(!snapshot.source_index.files.iter().any(|file| {
        file.scanned_path == "src/overlay_link.rs"
            || file.overlay_version.as_deref() == Some("editor-escape")
            || file.text.contains("overlay_escape_marker")
            || file.text.contains("outside_overlay_target")
    }));
    Ok(())
}

#[test]
#[cfg(feature = "unstable-api")]
fn route_topology_tracks_nested_merged_layers_fallback_state_and_unresolved(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("route_topology")?;
    let manifest = path(fixture.path().join("Cargo.toml"))?;
    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(manifest.clone()),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    assert_eq!(snapshot.route_index.routes.len(), 4);

    let api_users = find_route(&snapshot, HttpMethod::Get, "/api/users")?;
    assert_eq!(api_users.declared_path, "/users");
    assert!(api_users
        .route_layers
        .iter()
        .any(|layer| layer == "auth_layer()"));
    assert!(api_users
        .router_layers
        .iter()
        .any(|layer| layer == "compression_layer()"));
    assert!(api_users.state.iter().any(|state| state == "AppState"));

    let status = find_route(&snapshot, HttpMethod::Get, "/status")?;
    assert!(status
        .router_layers
        .iter()
        .any(|layer| layer == "trace_layer()"));
    assert!(status
        .router_layers
        .iter()
        .any(|layer| layer == "compression_layer()"));

    find_route(&snapshot, HttpMethod::Get, "/dashboard")?;
    find_route(&snapshot, HttpMethod::Get, "/later")?;

    let fallbacks = snapshot
        .route_index
        .routers
        .iter()
        .flat_map(|router| &router.fallbacks)
        .filter_map(|fallback| fallback.handler_qualified_path.as_deref())
        .collect::<Vec<_>>();
    assert!(fallbacks.contains(&"admin_fallback"));
    assert!(fallbacks.contains(&"not_found"));

    assert!(snapshot
        .route_index
        .unresolved_references
        .iter()
        .any(|reference| {
            reference.kind == UnresolvedRouteReferenceKind::Merge
                && reference.reference.contains("external_router()")
                && reference.confidence == Confidence::Low
        }));

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("routes")
        .arg("--manifest-path")
        .arg(manifest.as_str())
        .output()?;
    assert!(
        output.status.success(),
        "inspect routes failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("/api/users"));
    assert!(stdout.contains("route_layers=[auth_layer()]"));
    assert!(stdout.contains("router_layers=[compression_layer()]"));
    assert!(stdout.contains("state=[AppState]"));
    assert!(stdout.contains("FALLBACK"));
    assert!(stdout.contains("not_found"));
    assert!(stdout.contains("UNRESOLVED"));
    assert!(stdout.contains("external_router()"));

    Ok(())
}

#[test]
fn config_relative_baseline_resolves_from_subdirectory() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;
    let nested = fixture.path().join("nested");
    fs::create_dir(&nested)?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(&nested)
        .arg("check")
        .arg("--manifest-path")
        .arg("../Cargo.toml")
        .arg("--config")
        .arg("../config/axum-doctor.toml")
        .arg("--format")
        .arg("json")
        .output()?;

    let value = parse_json_stdout(output)?;
    let diagnostics = value["diagnostics"]
        .as_array()
        .ok_or("diagnostics should be an array")?;
    assert!(!diagnostics.iter().any(|diagnostic| {
        diagnostic.get("id").and_then(serde_json::Value::as_str) == Some("AXD7003")
    }));
    assert_eq!(value["summary"]["baseline_ignored"].as_u64(), Some(1));
    Ok(())
}

#[test]
fn cli_baseline_override_is_workspace_relative_from_subdirectory(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;
    let nested = fixture.path().join("nested");
    fs::create_dir(&nested)?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(&nested)
        .arg("check")
        .arg("--manifest-path")
        .arg("../Cargo.toml")
        .arg("--baseline")
        .arg("config/baselines/current.json")
        .arg("--format")
        .arg("json")
        .output()?;

    let value = parse_json_stdout(output)?;
    assert_eq!(value["summary"]["baseline_ignored"].as_u64(), Some(1));
    Ok(())
}

#[test]
fn baseline_write_ignores_enabled_config_baseline() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;
    let current_baseline = fixture.path().join("config/baselines/current.json");
    let current_value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&current_baseline)?)?;
    let fingerprint = current_value["items"]
        .as_array()
        .and_then(|items| items.first())
        .and_then(|item| item["fingerprint"].as_str())
        .ok_or("fixture baseline fingerprint missing")?
        .to_string();

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(fixture.path())
        .arg("baseline")
        .arg("--write")
        .arg("--manifest-path")
        .arg("Cargo.toml")
        .arg("--config")
        .arg("config/axum-doctor.toml")
        .arg("--output")
        .arg("generated-baseline.json")
        .output()?;

    assert!(
        output.status.success(),
        "baseline --write failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let generated_path = fixture.path().join("generated-baseline.json");
    let generated: serde_json::Value = serde_json::from_str(&fs::read_to_string(generated_path)?)?;
    let generated_items = generated["items"]
        .as_array()
        .ok_or("generated baseline items should be an array")?;
    assert!(generated_items
        .iter()
        .any(|item| item["fingerprint"].as_str() == Some(fingerprint.as_str())));
    Ok(())
}

#[test]
fn stale_baseline_items_are_counted() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;
    let current_baseline = fixture.path().join("config/baselines/current.json");
    let current_value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&current_baseline)?)?;
    let fingerprint = current_value["items"]
        .as_array()
        .and_then(|items| items.first())
        .and_then(|item| item["fingerprint"].as_str())
        .ok_or("fixture baseline fingerprint missing")?;
    let baseline_path = fixture.path().join("axum-doctor-baseline.json");
    fs::write(
        &baseline_path,
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "created_at": "unix:1780000000",
            "tool_version": version(),
            "items": [
                {
                    "fingerprint": fingerprint,
                    "rule_id": "AXD7003",
                    "reason": "current finding"
                },
                {
                    "fingerprint": "AXDTEST:stale",
                    "rule_id": "AXDTEST",
                    "reason": "stale finding"
                }
            ]
        }))?,
    )?;

    let report = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        baseline: Some(Utf8PathBuf::from("axum-doctor-baseline.json")),
        ..ScanOptions::default()
    })?;

    assert_eq!(report.summary.baseline_ignored, 1);
    assert_eq!(report.summary.baseline_stale, 1);
    assert!(!report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.id == "AXD7003"));

    let value = serde_json::to_value(JsonReport::from(&report))?;
    assert_eq!(value["summary"]["baseline_stale"].as_u64(), Some(1));
    Ok(())
}

#[test]
fn baseline_check_exits_zero_for_fresh_baseline_with_current_findings(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(fixture.path())
        .arg("baseline")
        .arg("--check")
        .arg("--manifest-path")
        .arg("Cargo.toml")
        .arg("--output")
        .arg("config/baselines/current.json")
        .output()?;

    assert!(
        output.status.success(),
        "baseline --check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("is fresh"));
    Ok(())
}

#[test]
fn baseline_check_exits_one_for_stale_entries() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;
    let stale_baseline = fixture.path().join("stale-baseline.json");
    fs::write(
        &stale_baseline,
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "created_at": "unix:1780000000",
            "tool_version": version(),
            "items": [
                {
                    "fingerprint": "AXDTEST:stale",
                    "rule_id": "AXDTEST",
                    "reason": "stale finding"
                }
            ]
        }))?,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(fixture.path())
        .arg("baseline")
        .arg("--check")
        .arg("--manifest-path")
        .arg("Cargo.toml")
        .arg("--output")
        .arg("stale-baseline.json")
        .output()?;

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("1 stale"));
    Ok(())
}

#[test]
fn baseline_prune_removes_stale_entries_and_preserves_reasons(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;
    let current_baseline = fixture.path().join("config/baselines/current.json");
    let current_value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&current_baseline)?)?;
    let fingerprint = current_value["items"]
        .as_array()
        .and_then(|items| items.first())
        .and_then(|item| item["fingerprint"].as_str())
        .ok_or("fixture baseline fingerprint missing")?;
    let prune_baseline = fixture.path().join("prune-baseline.json");
    fs::write(
        &prune_baseline,
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "created_at": "unix:1780000000",
            "tool_version": version(),
            "items": [
                {
                    "fingerprint": fingerprint,
                    "rule_id": "AXD7003",
                    "reason": "keep me"
                },
                {
                    "fingerprint": "AXDTEST:stale",
                    "rule_id": "AXDTEST",
                    "reason": "remove me"
                }
            ]
        }))?,
    )?;

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(fixture.path())
        .arg("baseline")
        .arg("--prune")
        .arg("--manifest-path")
        .arg("Cargo.toml")
        .arg("--output")
        .arg("prune-baseline.json")
        .output()?;

    assert!(
        output.status.success(),
        "baseline --prune failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("removed 1 stale baseline entries"));

    let pruned: serde_json::Value = serde_json::from_str(&fs::read_to_string(prune_baseline)?)?;
    let items = pruned["items"]
        .as_array()
        .ok_or("pruned baseline items should be an array")?;
    assert_eq!(items.len(), 1);
    let item = items
        .first()
        .ok_or("one pruned baseline item should remain")?;
    assert_eq!(item["fingerprint"].as_str(), Some(fingerprint));
    assert_eq!(item["reason"].as_str(), Some("keep me"));
    Ok(())
}

#[test]
fn baseline_matches_after_line_movement_with_symbol_anchor(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    enable_permissive_cors_rule(fixture.path())?;
    let manifest = path(fixture.path().join("Cargo.toml"))?;

    let initial_report = run_check(&ScanOptions {
        manifest_path: Some(manifest.clone()),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    let fingerprint = initial_report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.id == "AXD3005")
        .map(|diagnostic| diagnostic.fingerprint.clone())
        .ok_or("AXD3005 diagnostic missing before baseline write")?;
    assert!(fingerprint.contains("symbol-app"));

    let source_path = fixture.path().join("src/main.rs");
    let source = fs::read_to_string(&source_path)?;
    fs::write(&source_path, format!("\n{source}"))?;

    let baseline_path = fixture.path().join("axum-doctor-baseline.json");
    fs::write(
        &baseline_path,
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "created_at": "unix:1780000000",
            "tool_version": version(),
            "items": [
                {
                    "fingerprint": fingerprint,
                    "rule_id": "AXD3005",
                    "reason": "test baseline"
                }
            ]
        }))?,
    )?;

    let report = run_check(&ScanOptions {
        manifest_path: Some(manifest),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        baseline: Some(Utf8PathBuf::from("axum-doctor-baseline.json")),
        ..ScanOptions::default()
    })?;

    assert!(!report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.id == "AXD3005"));
    assert_eq!(report.summary.baseline_ignored, 1);
    Ok(())
}

#[test]
fn pipeline_applies_severity_overrides() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let config = fixture.path().join("axum-doctor.toml");
    fs::write(
        &config,
        r#"version = 1

[rules]
AXD3005 = "warn"
"#,
    )?;

    let report = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        config_path: Some(path(config)?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    let diagnostic = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.id == "AXD3005")
        .ok_or("AXD3005 diagnostic missing with severity override")?;

    assert_eq!(diagnostic.severity, axum_doctor::Severity::Warn);
    Ok(())
}

#[test]
fn pipeline_filters_low_confidence_unless_included() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("permissive_cors")?;
    let config = fixture.path().join("axum-doctor.toml");
    fs::write(
        &config,
        r#"version = 1

[rules.AXD3005]
confidence = "low"
"#,
    )?;

    let report = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        config_path: Some(path(config.clone())?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    assert!(!report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.id == "AXD3005"));

    fs::write(
        &config,
        r#"version = 1
include_low_confidence = true

[rules.AXD3005]
confidence = "low"
"#,
    )?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        config_path: Some(path(config)?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    let diagnostic = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.id == "AXD3005")
        .ok_or("AXD3005 diagnostic missing when low confidence included")?;

    assert_eq!(diagnostic.confidence, Confidence::Low);
    Ok(())
}

#[test]
fn missing_configured_baseline_is_error() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("config_relative_baseline", "AXD7003")?;
    let config = fixture.path().join("config/missing-baseline.toml");
    fs::write(
        &config,
        r#"version = 1

[baseline]
enabled = true
file = "baselines/missing.json"
"#,
    )?;

    let result = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        config_path: Some(path(config)?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    });
    let error = match result {
        Ok(_) => {
            return Err(std::io::Error::other("missing baseline should fail").into());
        }
        Err(error) => error,
    };
    let message = error.to_string();
    assert!(message.contains("baseline `"));
    assert!(message.contains("baselines/missing.json"));
    assert!(message.contains("does not exist"));
    Ok(())
}

#[test]
#[cfg(feature = "unstable-api")]
fn hardcoded_secret_literal_is_not_rendered() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture_enabling("hardcoded_secret", "AXD7003")?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(path(fixture.path().join("Cargo.toml"))?),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    let secret_diagnostic = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.id == "AXD7003")
        .ok_or("AXD7003 diagnostic missing from hardcoded_secret fixture")?;

    assert!(secret_diagnostic.evidence.iter().any(|evidence| {
        evidence.kind == "rule" && evidence.value == "AXD7003 hardcoded secret-like value"
    }));
    assert!(secret_diagnostic
        .evidence
        .iter()
        .any(|evidence| { evidence.kind == "identifier" && evidence.value == "JWT_SECRET" }));
    assert!(secret_diagnostic.evidence.iter().any(|evidence| {
        evidence.kind == "value_class" && evidence.value == "credential-shaped string"
    }));

    for diagnostic in &report.diagnostics {
        for evidence in &diagnostic.evidence {
            assert!(!evidence.value.contains(HARD_CODED_SECRET_SENTINEL));
        }
    }

    for format in [OutputFormat::Human, OutputFormat::Json, OutputFormat::Sarif] {
        let rendered = render_report(&report, format)?;
        assert!(
            !rendered.contains(HARD_CODED_SECRET_SENTINEL),
            "{format:?} output contained the secret sentinel"
        );
    }

    Ok(())
}

#[test]
#[cfg(feature = "unstable-api")]
fn resolved_axum_versions_use_cargo_graph() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = copy_fixture("resolved_axum_versions")?;
    let manifest = path(fixture.path().join("Cargo.toml"))?;
    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(manifest.clone()),
        workspace: true,
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    assert_eq!(
        package_axum_version(&snapshot, "resolved-axum-exact")?,
        Some("0.8.4".to_string())
    );
    assert_eq!(
        package_axum_version(&snapshot, "resolved-axum-range")?,
        Some("0.8.5".to_string())
    );
    assert_eq!(
        package_axum_version(&snapshot, "resolved-axum-inherited")?,
        Some("0.8.6".to_string())
    );
    assert_eq!(package_axum_version(&snapshot, "resolved-non-axum")?, None);

    let axum_versions = snapshot
        .dependencies
        .versions_for("axum")
        .ok_or("dependency index is missing axum")?
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(axum_versions, vec!["0.8.4", "0.8.5", "0.8.6"]);

    let dependency_json = serde_json::to_value(&snapshot.dependencies)?;
    assert_eq!(
        dependency_json["versions"]["axum"],
        serde_json::json!(&axum_versions)
    );

    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("inspect")
        .arg("deps")
        .arg("--manifest-path")
        .arg(manifest.as_str())
        .arg("--workspace")
        .output()?;
    assert!(
        output.status.success(),
        "inspect deps failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let inspect_axum = stdout
        .lines()
        .find(|line| line.starts_with("axum"))
        .ok_or("inspect deps did not print axum")?;
    assert_eq!(
        inspect_axum,
        format!("{:<20} {}", "axum", axum_versions.join(", "))
    );
    assert!(!inspect_axum.contains(">=0.7"));
    assert!(!inspect_axum.contains("=0.8.4"));

    Ok(())
}

#[cfg(feature = "unstable-api")]
fn package_axum_version(
    snapshot: &ProjectSnapshot,
    package_name: &str,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let package = snapshot
        .workspace
        .packages
        .iter()
        .find(|package| package.name == package_name)
        .ok_or_else(|| std::io::Error::other(format!("package `{package_name}` is missing")))?;
    Ok(package.axum_version.as_ref().map(ToString::to_string))
}

#[cfg(feature = "unstable-api")]
fn find_route<'a>(
    snapshot: &'a ProjectSnapshot,
    method: HttpMethod,
    path: &str,
) -> Result<&'a RouteInfo, Box<dyn std::error::Error>> {
    snapshot
        .route_index
        .routes
        .iter()
        .find(|route| route.method == method && route.path == path)
        .ok_or_else(|| {
            std::io::Error::other(format!("missing route {} {path}", method.as_str())).into()
        })
}

fn parse_json_stdout(
    output: std::process::Output,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    if output.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(std::io::Error::other(format!(
            "command did not write JSON stdout; stderr: {stderr}"
        ))
        .into());
    }
    let stdout = String::from_utf8(output.stdout)?;
    Ok(serde_json::from_str(&stdout)?)
}

fn assert_json_diagnostic_id(
    value: &serde_json::Value,
    expected_id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let diagnostics = value["diagnostics"]
        .as_array()
        .ok_or("diagnostics should be an array")?;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.get("id").and_then(serde_json::Value::as_str) == Some(expected_id)
        }),
        "missing diagnostic id {expected_id}"
    );
    Ok(())
}

fn one_warning_max_warnings_config(max_warnings: usize) -> String {
    format!(
        r#"version = 1
profile = "prod"
fail_on = "error"
max_warnings = {max_warnings}

[output]
format = "json"

[rules]
AXD2001 = "off"
AXD2007 = "off"
AXD3001 = "off"
AXD3002 = "off"
AXD3003 = "off"
AXD3004 = "off"
AXD3005 = "warn"
"#
    )
}

fn one_low_confidence_warning_config() -> &'static str {
    r#"version = 1
profile = "prod"
fail_on = "warn"

[output]
format = "json"

[rules]
AXD2001 = "off"
AXD2007 = "off"
AXD3001 = "off"
AXD3002 = "off"
AXD3003 = "off"
AXD3004 = "off"

[rules.AXD3005]
severity = "warn"
confidence = "low"
"#
}

fn enable_permissive_cors_rule(root: &Path) -> std::io::Result<()> {
    fs::write(
        root.join("axum-doctor.toml"),
        "[rules]\nAXD3005 = 'error'\n",
    )
}

fn copy_fixture(name: &str) -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let destination = tempfile::tempdir()?;
    copy_dir(&source, destination.path())?;
    Ok(destination)
}

fn copy_fixture_enabling(
    name: &str,
    rule: &str,
) -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let fixture = copy_fixture(name)?;
    fs::write(
        fixture.path().join("axum-doctor.toml"),
        format!("[rules.{rule}]\nenabled = true\n"),
    )?;
    Ok(fixture)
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

#[cfg(feature = "unstable-api")]
fn write_basic_workspace(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::write(
        root.join("Cargo.toml"),
        r#"[package]
name = "boundary-fixture"
version = "0.1.0"
edition = "2021"
"#,
    )?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("src/main.rs"), "fn main() {}\n")?;
    Ok(())
}

fn path(path: std::path::PathBuf) -> Result<Utf8PathBuf, Box<dyn std::error::Error>> {
    Utf8PathBuf::from_path_buf(path)
        .map_err(|path| format!("path is not UTF-8: {}", path.display()).into())
}
