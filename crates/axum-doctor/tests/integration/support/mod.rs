pub mod cargo_home;
pub mod cases;
pub mod fixture;
pub mod lockfile;
pub mod stubs;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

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
