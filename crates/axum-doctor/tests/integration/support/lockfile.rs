use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::path::Path;

use cargo_metadata::{MetadataCommand, Source};
use semver::{Op, Version, VersionReq};
use serde::Serialize;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

#[derive(Serialize)]
struct Lockfile {
    version: u32,
    package: BTreeSet<LockedPackage>,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct LockedPackage {
    name: String,
    version: Version,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checksum: Option<String>,
    dependencies: BTreeSet<String>,
}

/// Locks the direct dependencies of the workspace at `root`, so scans need no resolver.
///
/// No published crate has the locked checksum. Cargo therefore rejects the lock, and the
/// scan fails, if a scan does resolve the dependencies.
pub fn lock_dependencies(root: &Path) -> Result<(), Box<dyn Error>> {
    let workspace = MetadataCommand::new()
        .manifest_path(root.join("Cargo.toml"))
        .no_deps()
        .exec()?;
    let mut package = BTreeSet::new();
    for member in &workspace.packages {
        let mut dependencies = BTreeSet::new();
        for dependency in &member.dependencies {
            let name = &dependency.name;
            let version = if let Some(path) = &dependency.path {
                workspace
                    .packages
                    .iter()
                    .find(|package| package.manifest_path.parent() == Some(path))
                    .ok_or_else(|| {
                        format!("only Cargo can resolve `{name}` outside the workspace")
                    })?
                    .version
                    .clone()
            } else {
                if !dependency.source.as_ref().is_some_and(Source::is_crates_io) {
                    return Err(format!("`{name}` does not come from crates.io").into());
                }
                let version = oldest_match(&dependency.req)?;
                package.insert(LockedPackage {
                    name: name.clone(),
                    version: version.clone(),
                    source: Some(CRATES_IO),
                    checksum: Some("0".repeat(64)),
                    dependencies: BTreeSet::new(),
                });
                version
            };
            dependencies.insert(format!("{name} {version}"));
        }
        package.insert(LockedPackage {
            name: member.name.to_string(),
            version: member.version.clone(),
            source: None,
            checksum: None,
            dependencies,
        });
    }
    let lock = Lockfile {
        version: 4,
        package,
    };
    Ok(fs::write(root.join("Cargo.lock"), toml::to_string(&lock)?)?)
}

fn oldest_match(requirement: &VersionReq) -> Result<Version, Box<dyn Error>> {
    match requirement.comparators.as_slice() {
        [only] if matches!(only.op, Op::Caret | Op::Exact) => Ok(Version {
            pre: only.pre.clone(),
            ..Version::new(only.major, only.minor.unwrap_or(0), only.patch.unwrap_or(0))
        }),
        _ => Err(format!("only Cargo can pick a version for `{requirement}`").into()),
    }
}
