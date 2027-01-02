pub mod cargo_env;
pub mod cases;
pub mod fixture;
pub mod lockfile;
pub mod stubs;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use axum_doctor::{run_check, Diagnostic, Profile, ScanOptions};
use camino::Utf8PathBuf;

/// Scans files in the production profile with one rule on, plus the defaults.
pub fn findings(
    files: &[(&str, &str)],
    rule: &str,
    settings: &str,
) -> Result<Vec<Diagnostic>, Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    let config = format!("{settings}\n[rules]\n{rule} = 'warn'\n");
    let package = (
        "Cargo.toml",
        "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
         [dependencies]\naxum = '0.8'\n[workspace]\n",
    );
    for (path, text) in [package, ("axum-doctor.toml", config.as_str())]
        .iter()
        .chain(files)
    {
        let path = root.join(path);
        fs::create_dir_all(path.parent().ok_or("file without a parent")?)?;
        fs::write(path, text)?;
    }
    lockfile::lock_dependencies(root.as_std_path())?;
    let mut diagnostics = run_check(&ScanOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        profile: Some(Profile::Prod),
        workspace: true,
        offline: true,
        ..ScanOptions::default()
    })?
    .diagnostics;
    diagnostics.retain(|diagnostic| diagnostic.id == rule);
    Ok(diagnostics)
}

pub fn enable_rules(root: &Path, ids: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let path = root.join("axum-doctor.toml");
    let mut config = if path.is_file() {
        toml::from_str::<toml::Table>(&fs::read_to_string(&path)?)?
    } else {
        toml::Table::new()
    };
    let rules = config
        .entry("rules")
        .or_insert_with(|| toml::Table::new().into())
        .as_table_mut()
        .ok_or("rules should be a table")?;
    for id in ids {
        rules
            .entry(*id)
            .or_insert_with(|| BTreeMap::from([("enabled", true)]).into());
    }
    Ok(fs::write(path, toml::to_string(&config)?)?)
}
