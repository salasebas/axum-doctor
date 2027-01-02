use std::error::Error;
use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::cargo_home::use_private_cargo_home;
use super::lockfile::lock_dependencies;
use super::stubs::stub_dependencies;

/// Copies a fixture to a directory where it can be scanned without a registry.
pub fn copy_fixture(name: &str) -> Result<TempDir, Box<dyn Error>> {
    use_private_cargo_home();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let destination = tempfile::tempdir()?;
    copy_dir(&source, destination.path())?;
    match name {
        "missing_lockfile" => stub_dependencies(destination.path())?,
        "resolved_axum_versions" | "workspace_rule_findings" => {}
        _ if destination.path().join("Cargo.lock").is_file() => {}
        _ => lock_dependencies(destination.path())?,
    }
    Ok(destination)
}

fn copy_dir(source: &Path, destination: &Path) -> Result<(), Box<dyn Error>> {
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
