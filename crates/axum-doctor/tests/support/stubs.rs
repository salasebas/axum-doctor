#[path = "cargo_home.rs"]
mod cargo_home;

use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

pub use cargo_home::use_private_cargo_home;
use toml::{Table, Value};

/// Replaces registry dependencies with empty local crates, so Cargo resolves them offline.
pub fn stub_dependencies(root: &Path) -> Result<(), Box<dyn Error>> {
    use_private_cargo_home();
    match fs::remove_file(root.join("Cargo.lock")) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let mut manifest = read_manifest(root)?;
    if let Some(workspace) = manifest.get_mut("workspace").and_then(Value::as_table_mut) {
        for member in string_list(workspace.get("members"))? {
            let member = root.join(member);
            let mut manifest = read_manifest(&member)?;
            stub_manifest(root, &mut manifest)?;
            write_manifest(&member, &manifest)?;
        }
        let mut exclude = string_list(workspace.get("exclude"))?;
        exclude.push("stubs".to_owned());
        workspace.insert("exclude".to_owned(), exclude.into());
    }
    stub_manifest(root, &mut manifest)?;
    write_manifest(root, &manifest)
}

fn stub_manifest(root: &Path, manifest: &mut Table) -> Result<(), Box<dyn Error>> {
    for kind in ["dependencies", "dev-dependencies"] {
        let Some(dependencies) = manifest.get_mut(kind).and_then(Value::as_table_mut) else {
            continue;
        };
        for (name, dependency) in dependencies {
            let Value::String(requirement) = dependency else {
                if dependency.get("path").is_some() {
                    continue;
                }
                return Err(format!("`{name}` needs a plain version to be stubbed").into());
            };
            let stub = root.join("stubs").join(name);
            fs::create_dir_all(stub.join("src"))?;
            fs::write(stub.join("src/lib.rs"), "")?;
            let missing_parts = 2_usize.saturating_sub(requirement.matches('.').count());
            let version = format!("{requirement}{}", ".0".repeat(missing_parts));
            fs::write(
                stub.join("Cargo.toml"),
                format!("[package]\nname = '{name}'\nversion = '{version}'\nedition = '2021'\n"),
            )?;
            let path = stub.to_str().ok_or("stub path is not UTF-8")?.to_owned();
            *dependency = Table::from_iter([("path".to_owned(), path.into())]).into();
        }
    }
    Ok(())
}

fn string_list(value: Option<&Value>) -> Result<Vec<String>, toml::de::Error> {
    value.map_or_else(|| Ok(Vec::new()), |value| value.clone().try_into())
}

fn read_manifest(package: &Path) -> Result<Table, Box<dyn Error>> {
    Ok(toml::from_str(&fs::read_to_string(
        package.join("Cargo.toml"),
    )?)?)
}

fn write_manifest(package: &Path, manifest: &Table) -> Result<(), Box<dyn Error>> {
    Ok(fs::write(
        package.join("Cargo.toml"),
        toml::to_string(manifest)?,
    )?)
}
