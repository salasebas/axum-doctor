use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use axum_doctor::{run_check, ScanOptions};
use semver::{Op, Version, VersionReq};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use super::cargo_env::set_cargo_env;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";
const KEYS_WITHOUT_EFFECT: [&str; 3] = ["default-features", "features", "optional"];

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

#[derive(Deserialize)]
struct Manifest {
    package: Option<Package>,
    #[serde(default)]
    workspace: Workspace,
    #[serde(flatten)]
    dependencies: DependencyTables,
    #[serde(default)]
    target: BTreeMap<String, DependencyTables>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: Version,
}

#[derive(Default, Deserialize)]
struct Workspace {
    #[serde(default)]
    members: Vec<String>,
    #[serde(default)]
    dependencies: Table,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct DependencyTables {
    dependencies: Table,
    dev_dependencies: Table,
    build_dependencies: Table,
}

#[derive(Deserialize)]
struct Dependency {
    version: Option<VersionReq>,
    path: Option<PathBuf>,
    package: Option<String>,
    #[serde(default)]
    workspace: bool,
    #[serde(flatten)]
    other: Table,
}

struct Member {
    root: PathBuf,
    package: Package,
    tables: Vec<DependencyTables>,
}

/// Locks the direct dependencies of the workspace at `root`, so scans need no resolver.
///
/// A scan resolves the dependencies when this lock does not match the manifests. Cargo then
/// has no registry to read, and no published crate has the locked checksum, so the scan fails.
pub fn lock_dependencies(root: &Path) -> Result<(), Box<dyn Error>> {
    set_cargo_env();
    let (members, inherited) = read_workspace(root)?;
    let mut package = BTreeSet::new();
    for member in &members {
        let mut dependencies = BTreeSet::new();
        for (key, declared) in member.tables.iter().flat_map(DependencyTables::iter) {
            let mut dependency = Dependency::read(key, declared)?;
            let mut directory = member.root.as_path();
            if dependency.workspace {
                let declared = inherited
                    .get(key)
                    .ok_or_else(|| format!("the workspace does not declare `{key}`"))?;
                dependency = Dependency::read(key, declared)?;
                directory = root;
            }
            let name = dependency.package.as_ref().unwrap_or(key);
            let version = if let Some(path) = &dependency.path {
                let path = fs::canonicalize(directory.join(path))?;
                members
                    .iter()
                    .find(|member| member.root == path && member.package.name == *name)
                    .ok_or_else(|| {
                        format!("only Cargo can resolve `{name}` outside the workspace members")
                    })?
                    .package
                    .version
                    .clone()
            } else {
                let version = oldest_match(name, dependency.version.as_ref())?;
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
            name: member.package.name.clone(),
            version: member.package.version.clone(),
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

fn read_workspace(root: &Path) -> Result<(Vec<Member>, Table), Box<dyn Error>> {
    let manifest = read_manifest(root)?;
    let mut roots = Vec::new();
    for member in &manifest.workspace.members {
        if let Some(parent) = member.strip_suffix("/*") {
            for entry in fs::read_dir(root.join(parent))? {
                roots.push(entry?.path());
            }
        } else {
            roots.push(root.join(member));
        }
    }
    let inherited = manifest.workspace.dependencies.clone();
    let mut members = Vec::new();
    if manifest.package.is_some() {
        members.push(Member::new(root, manifest)?);
    }
    for root in roots {
        members.push(Member::new(&root, read_manifest(&root)?)?);
    }
    Ok((members, inherited))
}

fn read_manifest(package: &Path) -> Result<Manifest, Box<dyn Error>> {
    let path = package.join("Cargo.toml");
    let text = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?)
}

impl Member {
    fn new(root: &Path, manifest: Manifest) -> Result<Self, Box<dyn Error>> {
        let mut tables = vec![manifest.dependencies];
        tables.extend(manifest.target.into_values());
        Ok(Self {
            root: fs::canonicalize(root)?,
            package: manifest
                .package
                .ok_or_else(|| format!("{} is not a package", root.display()))?,
            tables,
        })
    }
}

impl DependencyTables {
    fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        [
            &self.dependencies,
            &self.dev_dependencies,
            &self.build_dependencies,
        ]
        .into_iter()
        .flatten()
    }
}

impl Dependency {
    fn read(name: &str, declared: &Value) -> Result<Self, Box<dyn Error>> {
        let table = match declared {
            Value::String(_) => Table::from_iter([("version".to_owned(), declared.clone())]),
            _ => declared.clone().try_into()?,
        };
        let dependency: Self = table.try_into()?;
        let mut other = dependency.other.keys();
        if let Some(key) = other.find(|key| !KEYS_WITHOUT_EFFECT.contains(&key.as_str())) {
            return Err(format!("only Cargo can resolve `{name}` with `{key}`").into());
        }
        Ok(dependency)
    }
}

fn oldest_match(name: &str, requirement: Option<&VersionReq>) -> Result<Version, Box<dyn Error>> {
    let comparators = requirement.map_or(&[][..], |requirement| &requirement.comparators);
    match comparators {
        [only] if matches!(only.op, Op::Caret | Op::Exact) => Ok(Version {
            pre: only.pre.clone(),
            ..Version::new(only.major, only.minor.unwrap_or(0), only.patch.unwrap_or(0))
        }),
        _ => Err(format!("only Cargo can pick a version of `{name}`").into()),
    }
}

fn write_manifests(root: &Path, app: &str) -> Result<(), Box<dyn Error>> {
    for (path, text) in [
        (
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['crates/*']\n\
             [workspace.dependencies]\naxum = '0.8'\nshared = { path = 'crates/shared' }\n",
        ),
        (
            "crates/shared/Cargo.toml",
            "[package]\nname = 'shared'\nversion = '1.2.3'\n",
        ),
        ("crates/shared/src/lib.rs", ""),
        (
            "crates/app/Cargo.toml",
            &format!("[package]\nname = 'app'\nversion = '0.1.0'\n{app}\n"),
        ),
        ("crates/app/src/lib.rs", "pub fn app() { dbg!(1); }"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().ok_or("file without a parent")?)?;
        fs::write(path, text)?;
    }
    Ok(())
}

#[test]
fn a_scan_accepts_the_lock_for_every_supported_dependency() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    write_manifests(
        temp.path(),
        "[dependencies]\n\
         axum = { workspace = true, features = ['macros'] }\n\
         shared.workspace = true\n\
         http = { package = 'tower-http', version = '0.6', optional = true }\n\
         [dev-dependencies]\ntokio = '1.40'\n\
         [build-dependencies]\ncc = '=1.2.3'\n\
         [target.'cfg(windows)'.dependencies]\nwinapi = '0.3'\n",
    )?;
    lock_dependencies(temp.path())?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(temp.path().join("Cargo.toml").try_into()?),
        ..ScanOptions::default()
    })?;
    assert!(report.diagnostics.iter().any(|d| d.id == "AXD4004"));
    Ok(())
}

#[test]
fn dependencies_that_need_cargo_are_not_locked() -> Result<(), Box<dyn Error>> {
    for (dependency, expected) in [
        ("axum = { git = 'https://example.com/axum' }", "with `git`"),
        ("axum = '>=0.7, <0.9'", "pick a version of `axum`"),
        ("axum = {}", "pick a version of `axum`"),
        ("app = { path = '../..' }", "outside the workspace members"),
        ("tokio.workspace = true", "does not declare `tokio`"),
    ] {
        let temp = tempfile::tempdir()?;
        write_manifests(temp.path(), &format!("[dependencies]\n{dependency}"))?;
        let error = lock_dependencies(temp.path()).err().ok_or(dependency)?;
        assert!(error.to_string().contains(expected), "{error}");
        assert!(!temp.path().join("Cargo.lock").exists(), "{dependency}");
    }
    Ok(())
}
