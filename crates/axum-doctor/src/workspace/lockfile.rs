//! Reads each member's axum version from `Cargo.lock` without resolving the dependency graph.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::{env, fs};

use cargo_metadata::{Dependency, Metadata, Package, Source};
use semver::{Version, VersionReq};
use serde::Deserialize;

#[derive(Deserialize)]
struct Lockfile {
    version: u32,
    #[serde(default)]
    package: Vec<LockedPackage>,
}

#[derive(Deserialize)]
struct LockedPackage {
    name: String,
    version: Version,
    source: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

impl LockedPackage {
    /// The source without the commit that Cargo appends to git sources.
    fn declared_source(&self) -> Option<&str> {
        let source = self.source.as_deref()?;
        Some(source.split_once('#').map_or(source, |(url, _)| url))
    }

    fn satisfies(&self, dependency: &Dependency, member_roots: &HashMap<&str, &Path>) -> bool {
        if self.name != dependency.name {
            return false;
        }
        let version_matches = dependency.req.matches(&self.version);
        if let Some(path) = &dependency.path {
            // Cargo reports a path dependency that has no version as `*`, which semver
            // does not match against prerelease members.
            return self.source.is_none()
                && member_roots.get(self.name.as_str()) == Some(&path.as_std_path())
                && (version_matches || dependency.req == VersionReq::STAR);
        }
        version_matches
            && self.declared_source() == dependency.source.as_ref().map(|s| s.repr.as_str())
    }
}

/// Returns the axum version of each member that depends on it, or `None` when only
/// Cargo's resolver can tell.
pub(super) fn axum_versions(members: &Metadata) -> Option<BTreeMap<String, Version>> {
    let root = members.workspace_root.as_std_path();
    if env::var_os("CARGO_RESOLVER_LOCKFILE_PATH").is_some()
        || !manifest_keeps_sources(&root.join("Cargo.toml"))
        || !cargo_configs().is_some_and(|configs| configs.iter().all(config_keeps_sources))
    {
        return None;
    }
    locked_axum_versions(members, &read_toml(&root.join("Cargo.lock"))?)
}

/// Reads the versions from `lock`, or returns `None` unless it proves every member's.
///
/// The number of local packages must match and every locked dependency must still be declared,
/// so that Cargo refreshes a lock that lists a removed member or dependency.
///
/// A changed feature list on an external dependency is invisible here. It can leave the lock
/// outdated, but it does not move the versions that members are pinned to.
fn locked_axum_versions(members: &Metadata, lock: &Lockfile) -> Option<BTreeMap<String, Version>> {
    if !matches!(lock.version, 3 | 4) {
        return None;
    }
    let mut packages: HashMap<&str, Vec<&LockedPackage>> = HashMap::new();
    for package in &lock.package {
        packages.entry(&package.name).or_default().push(package);
    }
    let local = lock
        .package
        .iter()
        .filter(|package| package.source.is_none());
    if local.count() != members.packages.len() {
        return None;
    }

    let member_roots = members
        .packages
        .iter()
        .map(|member| {
            Some((
                member.name.as_str(),
                member.manifest_path.parent()?.as_std_path(),
            ))
        })
        .collect::<Option<HashMap<_, _>>>()?;
    let mut versions = BTreeMap::new();
    for member in &members.packages {
        let locked = locked_dependencies(member, &packages)?;
        if !proves_versions(member, members, &locked, &member_roots) {
            return None;
        }
        let axum = locked.iter().filter(|locked| locked.name == "axum");
        if let Some(version) = axum.map(|axum| &axum.version).max() {
            versions.insert(member.name.to_string(), version.clone());
        }
    }
    Some(versions)
}

/// Tells whether Cargo resolves the dependencies of `member` to exactly the `locked` ones.
///
/// Cargo pins a dependency to the only locked package that satisfies the manifest, so there
/// must be exactly one for each. It rejects one package under two names. It ignores a
/// dependency on a package without a library, and only the axum from crates.io is known to
/// have one.
fn proves_versions(
    member: &Package,
    members: &Metadata,
    locked: &[&LockedPackage],
    member_roots: &HashMap<&str, &Path>,
) -> bool {
    let is_pinned = |declared: &Dependency| {
        let mut candidates = locked
            .iter()
            .filter(|locked| locked.satisfies(declared, member_roots));
        candidates.next().is_some() && candidates.next().is_none()
    };
    let is_declared_under_one_name = |locked: &&LockedPackage| {
        let mut names = member
            .dependencies
            .iter()
            .filter(|declared| locked.satisfies(declared, member_roots))
            .map(|declared| declared.rename.as_ref().unwrap_or(&declared.name));
        let first = names.next();
        first.is_some() && names.all(|name| Some(name) == first)
    };
    let is_resolved = |axum: &Dependency| {
        axum.source.as_ref().is_some_and(Source::is_crates_io)
            && (!axum.optional || is_enabled(axum, member, members))
    };
    let mut axum = member.dependencies.iter().filter(|d| d.name == "axum");
    member.dependencies.iter().all(is_pinned)
        && locked.iter().all(is_declared_under_one_name)
        && axum.all(is_resolved)
}

/// Finds a required dependency on `member` that asks for a feature listing `optional`.
///
/// Cargo always enables that. Longer feature chains are left to Cargo.
fn is_enabled(optional: &Dependency, member: &Package, members: &Metadata) -> bool {
    let key = optional.rename.as_ref().unwrap_or(&optional.name);
    let activation = format!("dep:{key}");
    members
        .packages
        .iter()
        .flat_map(|package| &package.dependencies)
        .filter(|d| !d.optional && d.path.as_deref() == member.manifest_path.parent())
        .flat_map(|dependency| &dependency.features)
        .filter_map(|feature| member.features.get(feature))
        .any(|values| values.contains(&activation))
}

/// Resolves the names in a member's lock entry, such as `http 0.2.12`.
fn locked_dependencies<'a>(
    member: &Package,
    packages: &HashMap<&str, Vec<&'a LockedPackage>>,
) -> Option<Vec<&'a LockedPackage>> {
    let entry = packages
        .get(member.name.as_str())?
        .iter()
        .find(|package| package.source.is_none() && package.version == member.version)?;
    entry
        .dependencies
        .iter()
        .map(|dependency| {
            let mut parts = dependency.split(' ');
            let candidates = packages.get(parts.next()?)?;
            let version = parts.next();
            let source = parts.next();
            let mut matches = candidates.iter().filter(|package| {
                version.is_none_or(|version| package.version.to_string() == version)
                    && source.is_none_or(|source| {
                        package.declared_source() == Some(source.trim_matches(['(', ')']))
                    })
            });
            let only = *matches.next()?;
            matches.next().is_none().then_some(only)
        })
        .collect()
}

fn manifest_keeps_sources(path: &Path) -> bool {
    read_toml::<toml::Table>(path).is_some_and(|manifest| {
        let patched = manifest
            .get("patch")
            .and_then(toml::Value::as_table)
            .is_some_and(|sources| !sources.values().all(is_empty_table));
        !patched && manifest.get("replace").is_none_or(is_empty_table)
    })
}

fn is_empty_table(value: &toml::Value) -> bool {
    value.as_table().is_some_and(toml::Table::is_empty)
}

fn config_keeps_sources(config: &toml::Table) -> bool {
    let moves_lockfile = config
        .get("resolver")
        .is_some_and(|resolver| resolver.get("lockfile-path").is_some());
    let overrides = ["include", "patch", "paths"];
    !moves_lockfile && !overrides.iter().any(|key| config.contains_key(*key))
}

/// Reads the config files that Cargo merges, from the current directory, its ancestors
/// and `CARGO_HOME`. Returns `None` when one is unreadable.
fn cargo_configs() -> Option<Vec<toml::Table>> {
    let current_dir = env::current_dir().ok()?;
    let cargo_home = env::var_os("CARGO_HOME")
        .filter(|home| !home.is_empty())
        .map(|home| current_dir.join(home))
        .or_else(|| Some(env::home_dir()?.join(".cargo")))?;
    current_dir
        .ancestors()
        .map(|directory| directory.join(".cargo"))
        .chain([cargo_home])
        .flat_map(|directory| [directory.join("config"), directory.join("config.toml")])
        .filter(|path: &PathBuf| path.exists())
        .map(|path| read_toml(&path))
        .collect()
}

fn read_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    toml::from_str(&fs::read_to_string(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use cargo_metadata::MetadataCommand;
    use tempfile::TempDir;

    use super::*;
    use crate::workspace::resolved_axum_versions;

    type Versions = BTreeMap<String, Version>;
    type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// Writes members `app` and `web` with a lock that pins axum 0.7.9 and 0.8.1.
    ///
    /// The registry also has 0.8.9, and `helper` depends on axum 0.8.
    fn workspace(app: &str, web: &str) -> TestResult<TempDir> {
        let dir = tempfile::tempdir()?;
        let write = |path: &str, text: &str| -> TestResult {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().ok_or("file without a parent")?)?;
            Ok(fs::write(path, text)?)
        };
        let write_package = |root: &str, name: &str, version: &str, rest: &str| -> TestResult {
            write(&format!("{root}/src/lib.rs"), "")?;
            write(
                &format!("{root}/Cargo.toml"),
                &format!(
                    "[package]\nname = '{name}'\nversion = '{version}'\nedition = '2021'\n{rest}"
                ),
            )
        };
        write(
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['app', 'web']\n",
        )?;
        write_package("app", "app", "0.1.0", app)?;
        write_package("web", "web", "0.1.0", web)?;
        for (name, version, rest) in [
            ("axum", "0.7.9", ""),
            ("axum", "0.8.1", ""),
            ("axum", "0.8.9", ""),
            ("helper", "1.0.0", "[dependencies]\naxum = '0.8'\n"),
        ] {
            let root = format!("vendor/{name}-{version}");
            write_package(&root, name, version, rest)?;
            write(
                &format!("{root}/.cargo-checksum.json"),
                &format!(r#"{{"files":{{}},"package":"{}"}}"#, "0".repeat(64)),
            )?;
        }
        write(
            "home/config.toml",
            &format!(
                "[source.crates-io]\nreplace-with = 'vendored'\n\
                 [source.vendored]\ndirectory = {:?}\n",
                dir.path().join("vendor")
            ),
        )?;
        metadata(&dir, &["--offline"])?;
        let lock = fs::read_to_string(dir.path().join("Cargo.lock"))?;
        write("Cargo.lock", &lock.replace("0.8.9", "0.8.1"))?;
        Ok(dir)
    }

    fn metadata(workspace: &TempDir, flags: &[&str]) -> TestResult<Metadata> {
        let flags = flags.iter().map(ToString::to_string).collect::<Vec<_>>();
        Ok(MetadataCommand::new()
            .current_dir(workspace.path())
            .env("CARGO_HOME", workspace.path().join("home"))
            .env_remove("CARGO_RESOLVER_LOCKFILE_PATH")
            .other_options(flags)
            .exec()?)
    }

    /// Returns the versions from the lock and from Cargo's resolved graph.
    fn versions(workspace: &TempDir, flags: &[&str]) -> TestResult<(Option<Versions>, Versions)> {
        let lock = read_toml(&workspace.path().join("Cargo.lock")).ok_or("unreadable lock")?;
        let members = metadata(workspace, &["--no-deps"])?;
        let locked = locked_axum_versions(&members, &lock);
        let resolved = resolved_axum_versions(&metadata(workspace, flags)?);
        Ok((locked, resolved))
    }

    const AXUM_08: &str = "[dependencies]\naxum = '0.8'\n";
    const OPTIONAL_AXUM: &str = "[dependencies]\naxum = { version = '0.8', optional = true }\n\
        [features]\nserver = ['dep:axum']\nall = ['server']\n";

    #[test]
    fn locked_versions_equal_the_resolved_graph() -> TestResult {
        for (app, web, expected) in [
            (AXUM_08, "", &[("app", "0.8.1")][..]),
            (
                "[dependencies]\nhttp = { package = 'axum', version = '0.8' }\n",
                "[dependencies]\naxum = '0.7'\n",
                &[("app", "0.8.1"), ("web", "0.7.9")],
            ),
            (
                "[build-dependencies]\naxum = '0.8'\n",
                "[dev-dependencies]\naxum = '0.7'\n",
                &[("app", "0.8.1"), ("web", "0.7.9")],
            ),
            (
                "[target.'cfg(windows)'.dependencies]\naxum = '0.8'\n",
                "[target.'cfg(unix)'.dependencies]\naxum = '0.7'\n",
                &[("app", "0.8.1"), ("web", "0.7.9")],
            ),
            (
                "[dependencies]\naxum = '0.7'\nnext = { package = 'axum', version = '0.8' }\n",
                "[dependencies]\naxum = '0.8'\n\
                 [dev-dependencies]\nold = { package = 'axum', version = '0.7' }\n",
                &[("app", "0.8.1"), ("web", "0.8.1")],
            ),
            (
                "[target.'cfg(windows)'.build-dependencies]\n\
                 next = { package = 'axum', version = '0.8' }\n\
                 [dependencies]\naxum = '0.7'\n",
                "",
                &[("app", "0.8.1")],
            ),
            (
                "[dependencies]\nhelper = '1'\n",
                "[dependencies]\naxum = '0.7'\n",
                &[("web", "0.7.9")],
            ),
            (
                "[dependencies]\nweb = { path = '../web', features = ['server'] }\n",
                OPTIONAL_AXUM,
                &[("web", "0.8.1")],
            ),
            (
                "[target.'cfg(windows)'.dev-dependencies]\n\
                 web = { path = '../web', default-features = false, features = ['next'] }\n",
                "[dependencies]\n\
                 next = { package = 'axum', version = '0.8', optional = true }\n",
                &[("web", "0.8.1")],
            ),
        ] {
            let workspace = workspace(app, web)?;
            let (locked, resolved) = versions(&workspace, &["--offline", "--locked"])?;
            let expected = expected
                .iter()
                .map(|(name, version)| Ok((name.to_string(), version.parse()?)))
                .collect::<TestResult<BTreeMap<_, _>>>()?;
            assert_eq!(resolved, expected, "{app}\n{web}");
            assert_eq!(locked, Some(resolved), "{app}\n{web}");
        }
        Ok(())
    }

    #[test]
    fn optional_axum_is_left_to_cargo_unless_a_member_requires_it() -> TestResult {
        for (app, resolved_axum) in [
            ("[dependencies]\nweb = { path = '../web' }\n", None),
            (
                "[dependencies]\n\
                 web = { path = '../web', features = ['server'], optional = true }\n",
                None,
            ),
            (
                "[dependencies]\nweb = { path = '../web', features = ['all'] }\n",
                Some("0.8.1"),
            ),
        ] {
            let workspace = workspace(app, OPTIONAL_AXUM)?;
            let (locked, resolved) = versions(&workspace, &["--offline", "--locked"])?;
            assert_eq!(locked, None, "{app}");
            let resolved = resolved.get("web").map(ToString::to_string);
            assert_eq!(resolved.as_deref(), resolved_axum, "{app}");
        }
        Ok(())
    }

    #[test]
    fn requirement_with_two_locked_candidates_is_left_to_cargo() -> TestResult {
        let manifest = |dev: &str| {
            format!("[dependencies]\naxum = '0.7'\n[dev-dependencies]\naxum = '{dev}'\n")
        };
        let workspace = workspace(&manifest("0.8"), "")?;
        let path = workspace.path().join("app/Cargo.toml");
        let changed = fs::read_to_string(&path)?.replace(&manifest("0.8"), &manifest(">=0.7"));
        fs::write(path, changed)?;
        let (locked, resolved) = versions(&workspace, &["--offline"])?;
        assert_eq!(resolved.get("app"), Some(&Version::new(0, 7, 9)));
        assert_eq!(locked, None);
        Ok(())
    }
}
