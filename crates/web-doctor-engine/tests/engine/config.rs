use std::path::PathBuf;

use camino::Utf8PathBuf;
use web_doctor_engine::config::DoctorConfig;
use web_doctor_engine::{Analyzer, DoctorError};

use crate::framework::TINY;

#[test]
fn config_validation_rejects_unsupported_version() -> Result<(), Box<dyn std::error::Error>> {
    let message = config_error_message("version = 2\n")?;

    assert!(message.contains("unsupported config version `2`"));
    assert!(message.contains("supported version is `1`"));
    Ok(())
}

#[test]
fn config_validation_rejects_unknown_top_level_field() -> Result<(), Box<dyn std::error::Error>> {
    let message = config_error_message(
        r#"version = 1
mystery_token = "SHOULD_NOT_RENDER"
"#,
    )?;

    assert!(message.contains("mystery_token"));
    assert!(!message.contains("SHOULD_NOT_RENDER"));
    Ok(())
}

#[test]
fn config_validation_rejects_unknown_nested_field() -> Result<(), Box<dyn std::error::Error>> {
    let message = config_error_message(
        r#"version = 1

[output]
formatter = "json"
"#,
    )?;

    assert!(message.contains("output.formatter"));
    Ok(())
}

#[test]
fn config_validation_rejects_auth_markers_that_are_not_names(
) -> Result<(), Box<dyn std::error::Error>> {
    for (field, marker) in [
        ("auth_extractors", ""),
        ("auth_extractors", "auth::User"),
        ("auth_middleware", "auth_layer("),
        ("auth_middleware", " auth_layer"),
        ("auth_middleware", "r#auth_layer"),
    ] {
        let message = config_error_message(&format!(
            "version = 1\n[detect]\n{field} = [\"valid_name\", \"{marker}\"]\n"
        ))?;
        let expected = format!("`detect.{field}`");
        assert!(message.contains(&expected), "{message}");
        assert!(message.contains(&format!("`{marker}`")), "{message}");
    }
    Ok(())
}

#[test]
fn config_validation_accepts_only_the_rules_in_the_catalog(
) -> Result<(), Box<dyn std::error::Error>> {
    for rule in ["TNY001", "AXD0003"] {
        load_config(&format!("[rules]\n{rule} = 'warn'"))??;
    }
    for rule in ["TNY999", "ACT2003", "AXD3006", "tny001"] {
        let message = config_error_message(&format!("[rules]\n{rule} = 'warn'"))?;
        assert!(
            message.contains(&format!("unknown rule id `{rule}`")),
            "{message}"
        );
        assert!(!message.contains("TNY001"), "{message}");
    }
    Ok(())
}

#[test]
fn config_validation_rejects_reserved_sections() -> Result<(), Box<dyn std::error::Error>> {
    let extensions = config_error_message(
        r#"version = 1

[extensions]
secret = "SHOULD_NOT_RENDER"
"#,
    )?;
    assert!(extensions.contains("reserved config section `[extensions]`"));
    assert!(!extensions.contains("SHOULD_NOT_RENDER"));

    let packages = config_error_message(
        r#"version = 1

[packages.api]
profile = "ci"
"#,
    )?;
    assert!(packages.contains("package override config section `[packages]`"));
    Ok(())
}

#[test]
fn rule_tables_resolve_against_the_default_of_each_rule() -> Result<(), Box<dyn std::error::Error>>
{
    let analyzer = Analyzer::new(&[&TINY]);
    let catalog = analyzer.catalog();
    for (config, opt_in, on_by_default) in [
        ("", false, true),
        ("[rules]\nRULE = 'warn'", true, true),
        ("[rules]\nRULE = 'off'", false, false),
        ("[rules.RULE]", false, true),
        ("[rules.RULE]\nenabled = true", true, true),
        ("[rules.RULE]\nenabled = false", false, false),
        ("[rules.RULE]\nseverity = 'warn'", true, true),
        ("[rules.RULE]\nseverity = 'off'", false, false),
        ("[rules.RULE]\nconfidence = 'high'", true, true),
        (
            "[rules.RULE]\nseverity = 'warn'\nconfidence = 'high'",
            true,
            true,
        ),
        (
            "[rules.RULE]\nenabled = false\nseverity = 'error'",
            false,
            false,
        ),
        (
            "[rules.RULE]\nenabled = true\nseverity = 'off'",
            false,
            false,
        ),
    ] {
        for (rule_id, expected) in [("AXD9002", opt_in), ("TNY001", on_by_default)] {
            let config = load_config(&config.replace("RULE", rule_id))??;
            let settings = catalog.settings(&config);
            assert_eq!(settings.is_enabled(rule_id), expected, "{:?}", config.rules);
        }
    }
    Ok(())
}

fn config_error_message(text: &str) -> Result<String, Box<dyn std::error::Error>> {
    let result = load_config(text)?;
    match result {
        Ok(_) => Err(std::io::Error::other("config should fail validation").into()),
        Err(error) => {
            assert_eq!(error.exit_code(), 2);
            Ok(error.to_string())
        }
    }
}

fn load_config(
    text: &str,
) -> Result<Result<DoctorConfig, DoctorError>, Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    std::fs::write(directory.path().join("axum-doctor.toml"), text)?;
    let workspace_root = utf8_path(directory.path().to_path_buf())?;
    let analyzer = Analyzer::new(&[&TINY]);
    Ok(DoctorConfig::load(
        analyzer.catalog(),
        &workspace_root,
        None,
        None,
        None,
    ))
}

fn utf8_path(path: PathBuf) -> Result<Utf8PathBuf, Box<dyn std::error::Error>> {
    Utf8PathBuf::from_path_buf(path)
        .map_err(|path| format!("path is not UTF-8: {}", path.display()).into())
}
