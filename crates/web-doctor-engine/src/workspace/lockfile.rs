//! Reads the framework versions of each member from `Cargo.lock` without resolving the dependency graph.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{env, fs};

use camino::Utf8Path;
use cargo_metadata::{Dependency, Edition, Metadata, Package, Source};
use semver::{Version, VersionReq};
use serde::Deserialize;

use super::FrameworkVersions;

#[derive(Deserialize)]
struct Lockfile {
    version: u32,
    #[serde(default)]
    package: Vec<LockedPackage>,
    patch: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct LockedPackage {
    name: String,
    version: Version,
    source: Option<Source>,
    #[serde(default)]
    dependencies: Vec<String>,
}

impl LockedPackage {
    /// The source without the commit that Cargo appends to git sources.
    fn declared_source(&self) -> Option<&str> {
        let source = self.source.as_ref()?.repr.as_str();
        Some(source.split_once('#').map_or(source, |(url, _)| url))
    }

    fn satisfies(&self, dependency: &Dependency, member_roots: &HashMap<&str, &Utf8Path>) -> bool {
        if self.name != dependency.name {
            return false;
        }
        let version_matches = dependency.req.matches(&self.version);
        if let Some(path) = &dependency.path {
            // Cargo reports a path dependency that has no version as `*`, which semver
            // does not match against prerelease members.
            return self.source.is_none()
                && member_roots.get(self.name.as_str()) == Some(&without_verbatim_prefix(path))
                && (version_matches || dependency.req == VersionReq::STAR);
        }
        version_matches
            && self.declared_source() == dependency.source.as_ref().map(|s| s.repr.as_str())
    }
}

/// Returns the version of each framework that a member depends on, or `None` when only
/// Cargo's resolver can tell.
pub(super) fn framework_versions(
    members: &Metadata,
    frameworks: &[&str],
) -> Option<FrameworkVersions> {
    let root = members.workspace_root.as_std_path();
    if env::var_os("CARGO_RESOLVER_LOCKFILE_PATH").is_some()
        || !cargo_configs().is_some_and(|configs| configs.iter().all(config_keeps_sources))
    {
        return None;
    }
    locked_versions(members, &read_toml(&root.join("Cargo.lock"))?, frameworks)
}

/// Reads the versions from `lock`, or returns `None` unless it proves every member's.
///
/// A changed feature list on an external dependency is invisible here. It can leave the lock
/// outdated, but it does not move the versions that members are pinned to.
fn locked_versions(
    members: &Metadata,
    lock: &Lockfile,
    frameworks: &[&str],
) -> Option<FrameworkVersions> {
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
    let patch_count = locked_patch_count(members, &packages, frameworks)?;
    if local.count() != members.packages.len() + patch_count
        || (patch_count > 0 && lock.patch.is_some())
    {
        return None;
    }

    let member_roots = members
        .packages
        .iter()
        .map(|member| Some((member.name.as_str(), package_root(member)?)))
        .collect::<Option<HashMap<_, _>>>()?;
    let mut versions = BTreeMap::new();
    for member in &members.packages {
        let entry = packages
            .get(member.name.as_str())?
            .iter()
            .find(|package| package.source.is_none() && package.version == member.version)?;
        let locked = locked_dependencies(entry, &packages)?;
        if !proves_versions(member, members, &locked, &member_roots, frameworks) {
            return None;
        }
        let mut used = BTreeMap::<String, Version>::new();
        for locked in &locked {
            if frameworks.contains(&locked.name.as_str())
                && used
                    .get(&locked.name)
                    .is_none_or(|known| *known < locked.version)
            {
                used.insert(locked.name.clone(), locked.version.clone());
            }
        }
        if !used.is_empty() {
            versions.insert(member.name.to_string(), used);
        }
    }
    Some(versions)
}

/// Tells whether Cargo resolves the dependencies of `member` to exactly the `locked` ones.
///
/// Cargo pins a dependency to the only locked package that satisfies the manifest, so there
/// must be exactly one for each. It rejects one package under two names. It ignores a
/// dependency on a package without a library, and only frameworks from crates.io are known to
/// have one.
fn proves_versions(
    member: &Package,
    members: &Metadata,
    locked: &[&LockedPackage],
    member_roots: &HashMap<&str, &Utf8Path>,
    frameworks: &[&str],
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
    let is_resolved = |framework: &Dependency| {
        framework.source.as_ref().is_some_and(Source::is_crates_io)
            && (!framework.optional || is_enabled(framework, member, members))
    };
    let mut used = member
        .dependencies
        .iter()
        .filter(|dependency| frameworks.contains(&dependency.name.as_str()));
    member.dependencies.iter().all(is_pinned)
        && locked.iter().all(is_declared_under_one_name)
        && used.all(is_resolved)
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
        .filter(|d| {
            let path = d.path.as_deref().map(without_verbatim_prefix);
            !d.optional && path == package_root(member)
        })
        .flat_map(|dependency| &dependency.features)
        .filter_map(|feature| member.features.get(feature))
        .any(|values| values.contains(&activation))
}

fn package_root(package: &Package) -> Option<&Utf8Path> {
    package.manifest_path.parent().map(without_verbatim_prefix)
}

/// Drops the prefix that `canonicalize` adds on Windows.
///
/// Given a manifest path with it, Cargo keeps it for members but not for path dependencies.
fn without_verbatim_prefix(path: &Utf8Path) -> &Utf8Path {
    path.as_str()
        .strip_prefix(r"\\?\")
        .map_or(path, Utf8Path::new)
}

fn locked_dependencies<'a>(
    entry: &LockedPackage,
    packages: &HashMap<&str, Vec<&'a LockedPackage>>,
) -> Option<Vec<&'a LockedPackage>> {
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

#[derive(Deserialize)]
struct WorkspaceManifest {
    #[serde(default)]
    patch: HashMap<String, HashMap<String, PathPatch>>,
    #[serde(default)]
    replace: toml::Table,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathPatch {
    path: PathBuf,
}

fn locked_patch_count(
    members: &Metadata,
    packages: &HashMap<&str, Vec<&LockedPackage>>,
    frameworks: &[&str],
) -> Option<usize> {
    let root = members.workspace_root.as_std_path();
    let mut manifest: WorkspaceManifest = read_toml(&root.join("Cargo.toml"))?;
    let patches = manifest.patch.remove("crates-io").unwrap_or_default();
    if !manifest.replace.is_empty() || manifest.patch.values().any(|other| !other.is_empty()) {
        return None;
    }
    for (name, patch) in &patches {
        if frameworks.contains(&name.as_str())
            || members.packages.iter().any(|member| {
                member.name.as_str() == name
                    || member.dependencies.iter().any(|dep| dep.name == *name)
            })
        {
            return None;
        }
        let [locked] = packages.get(name.as_str())?.as_slice() else {
            return None;
        };
        let transitive = packages
            .values()
            .flatten()
            .any(|parent| parent.source.is_some() && parent.dependencies.contains(name));
        if locked.source.is_some() || !transitive {
            return None;
        }
        let path = root.join(&patch.path);
        let fork: PatchManifest = read_toml(&path.join("Cargo.toml"))?;
        if fork.package.name != *name
            || fork.package.version != locked.version
            || fork.package.edition > Edition::E2024
            || !path.join("src/lib.rs").is_file()
        {
            return None;
        }
        patch_dependencies_match(fork, &locked_dependencies(locked, packages)?, frameworks)?;
    }
    Some(patches.len())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatchManifest {
    package: PatchPackage,
    #[serde(default)]
    features: HashMap<String, Vec<String>>,
    #[serde(default)]
    dependencies: HashMap<String, RegistryDependency>,
    #[serde(default, rename = "dev-dependencies")]
    dev_dependencies: HashMap<String, RegistryDependency>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatchPackage {
    name: String,
    version: Version,
    #[serde(default)]
    edition: Edition,
    #[serde(rename = "description")]
    _description: Option<String>,
    #[serde(rename = "license")]
    _license: Option<String>,
    #[serde(rename = "repository")]
    _repository: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum RegistryDependency {
    Simple(VersionReq),
    Detailed {
        version: VersionReq,
        #[serde(default)]
        optional: bool,
        #[serde(default)]
        features: Vec<String>,
        #[serde(rename = "default-features")]
        _default_features: Option<bool>,
    },
}

impl RegistryDependency {
    fn optional(&self) -> bool {
        matches!(self, Self::Detailed { optional: true, .. })
    }
}

fn patch_dependencies_match(
    manifest: PatchManifest,
    locked: &[&LockedPackage],
    frameworks: &[&str],
) -> Option<()> {
    let required = patch_feature_dependencies(&manifest)?;
    let mut matched = 0;
    for (name, spec) in &manifest.dependencies {
        if frameworks.contains(&name.as_str()) {
            return None;
        }
        let req = match spec {
            RegistryDependency::Simple(req) | RegistryDependency::Detailed { version: req, .. } => {
                req
            }
        };
        if let Some(dep) = locked.iter().find(|dep| dep.name == *name) {
            if !dep.source.as_ref().is_some_and(Source::is_crates_io) || !req.matches(&dep.version)
            {
                return None;
            }
            matched += 1;
        } else if !spec.optional() || required.contains(name.as_str()) {
            return None;
        }
    }
    (matched == locked.len()).then_some(())
}

fn patch_feature_dependencies(manifest: &PatchManifest) -> Option<HashSet<&str>> {
    let features = &manifest.features;
    if !features.keys().all(|name| simple_name(name)) {
        return None;
    }
    for (name, spec) in manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
    {
        if !simple_name(name) || features.contains_key(name) {
            return None;
        }
        if matches!(spec, RegistryDependency::Detailed { features, .. }
            if !features.iter().all(|name| simple_name(name)))
        {
            return None;
        }
    }
    if manifest
        .dev_dependencies
        .values()
        .any(RegistryDependency::optional)
    {
        return None;
    }
    let mut required = HashSet::new();
    let mut pending = vec!["default"];
    while let Some(feature) = pending.pop() {
        if !required.insert(feature) {
            continue;
        }
        if let Some(values) = features.get(feature) {
            pending.extend(values.iter().map(String::as_str));
        }
    }
    for value in features.values().flatten() {
        if let Some((name, feature)) = value.split_once('/') {
            if !simple_name(feature) || !manifest.dependencies.contains_key(name) {
                return None;
            }
            required.insert(name);
        } else if !features.contains_key(value) && !manifest.dependencies.get(value)?.optional() {
            return None;
        }
    }
    Some(required)
}

fn simple_name(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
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
    use crate::workspace::resolved_versions;

    const FRAMEWORKS: [&str; 2] = ["axum", "actix-web"];

    type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// Vendored crates and a target directory that every workspace in a test shares.
    ///
    /// Cargo keeps its `rustc` probes in the target directory.
    struct Registry {
        dir: TempDir,
    }

    impl Registry {
        /// Provides axum 0.7.9, 0.8.1 and 0.8.9, actix-web 4.11.0, and a `helper` that depends on axum 0.8.
        fn new() -> TestResult<Self> {
            let dir = tempfile::tempdir()?;
            let root = dir.path();
            for (name, version, rest) in [
                ("axum", "0.7.9", ""),
                ("axum", "0.8.1", ""),
                ("axum", "0.8.9", ""),
                ("actix-web", "4.11.0", ""),
                ("helper", "1.0.0", "[dependencies]\naxum = '0.8'\n"),
            ] {
                let package = root.join(format!("vendor/{name}-{version}"));
                write_package(&package, name, version, rest)?;
                fs::write(
                    package.join(".cargo-checksum.json"),
                    format!(r#"{{"files":{{}},"package":"{}"}}"#, "0".repeat(64)),
                )?;
            }
            fs::create_dir(root.join("target"))?;
            fs::create_dir(root.join("home"))?;
            fs::write(
                root.join("home/config.toml"),
                format!(
                    "[source.crates-io]\nreplace-with = 'vendored'\n\
                     [source.vendored]\ndirectory = {:?}\n",
                    root.join("vendor")
                ),
            )?;
            Ok(Self { dir })
        }

        /// Writes members `app` and `web` with a lock that pins axum 0.7.9 and 0.8.1.
        fn workspace(&self, app: &str, web: &str) -> TestResult<TempDir> {
            let workspace = tempfile::tempdir_in(&self.dir)?;
            let root = workspace.path();
            fs::write(
                root.join("Cargo.toml"),
                "[workspace]\nresolver = '2'\nmembers = ['app', 'web']\n",
            )?;
            write_package(&root.join("app"), "app", "0.1.0", app)?;
            write_package(&root.join("web"), "web", "0.1.0", web)?;
            self.metadata(&workspace, &["--offline"])?;
            let lock = fs::read_to_string(root.join("Cargo.lock"))?;
            fs::write(root.join("Cargo.lock"), lock.replace("0.8.9", "0.8.1"))?;
            Ok(workspace)
        }

        fn metadata(&self, workspace: &TempDir, flags: &[&str]) -> TestResult<Metadata> {
            let flags = flags.iter().map(ToString::to_string).collect::<Vec<_>>();
            Ok(MetadataCommand::new()
                .current_dir(workspace.path())
                .env("CARGO_HOME", self.dir.path().join("home"))
                .env("CARGO_TARGET_DIR", self.dir.path().join("target"))
                .env_remove("CARGO_RESOLVER_LOCKFILE_PATH")
                .other_options(flags)
                .exec()?)
        }

        /// Returns the versions from the lock and from Cargo's resolved graph.
        fn versions(
            &self,
            workspace: &TempDir,
            flags: &[&str],
        ) -> TestResult<(Option<FrameworkVersions>, FrameworkVersions)> {
            let lock = read_toml(&workspace.path().join("Cargo.lock")).ok_or("unreadable lock")?;
            let members = self.metadata(workspace, &["--no-deps"])?;
            let locked = locked_versions(&members, &lock, &FRAMEWORKS);
            let resolved = resolved_versions(&self.metadata(workspace, flags)?, &FRAMEWORKS);
            Ok((locked, resolved))
        }
    }

    fn write_package(root: &Path, name: &str, version: &str, rest: &str) -> TestResult {
        fs::create_dir_all(root.join("src"))?;
        fs::write(root.join("src/lib.rs"), "")?;
        let package =
            format!("[package]\nname = '{name}'\nversion = '{version}'\nedition = '2021'\n{rest}");
        Ok(fs::write(root.join("Cargo.toml"), package)?)
    }

    const AXUM_08: &str = "[dependencies]\naxum = '0.8'\n";
    const OPTIONAL_AXUM: &str = "[dependencies]\naxum = { version = '0.8', optional = true }\n\
        [features]\nserver = ['dep:axum']\nall = ['server']\n";

    #[test]
    fn locked_versions_equal_the_resolved_graph() -> TestResult {
        let registry = Registry::new()?;
        for (app, web, expected) in [
            (AXUM_08, "", &[("app", "axum", "0.8.1")][..]),
            (
                "[dependencies]\nhttp = { package = 'axum', version = '0.8' }\n",
                "[dependencies]\naxum = '0.7'\n",
                &[("app", "axum", "0.8.1"), ("web", "axum", "0.7.9")],
            ),
            (
                "[build-dependencies]\naxum = '0.8'\n",
                "[dev-dependencies]\naxum = '0.7'\n",
                &[("app", "axum", "0.8.1"), ("web", "axum", "0.7.9")],
            ),
            (
                "[target.'cfg(windows)'.dependencies]\naxum = '0.8'\n",
                "[target.'cfg(unix)'.dependencies]\naxum = '0.7'\n",
                &[("app", "axum", "0.8.1"), ("web", "axum", "0.7.9")],
            ),
            (
                "[dependencies]\naxum = '0.7'\nnext = { package = 'axum', version = '0.8' }\n",
                "[dependencies]\naxum = '0.8'\n\
                 [dev-dependencies]\nold = { package = 'axum', version = '0.7' }\n",
                &[("app", "axum", "0.8.1"), ("web", "axum", "0.8.1")],
            ),
            (
                "[target.'cfg(windows)'.build-dependencies]\n\
                 next = { package = 'axum', version = '0.8' }\n\
                 [dependencies]\naxum = '0.7'\n",
                "",
                &[("app", "axum", "0.8.1")],
            ),
            (
                "[dependencies]\naxum = '0.8'\nactix-web = '4'\n",
                "[dependencies]\nactix-web = '4'\n",
                &[
                    ("app", "axum", "0.8.1"),
                    ("app", "actix-web", "4.11.0"),
                    ("web", "actix-web", "4.11.0"),
                ],
            ),
            (
                "[dependencies]\nhelper = '1'\n",
                "[dependencies]\naxum = '0.7'\n",
                &[("web", "axum", "0.7.9")],
            ),
            (
                "[dependencies]\nweb = { path = '../web', features = ['server'] }\n",
                OPTIONAL_AXUM,
                &[("web", "axum", "0.8.1")],
            ),
            (
                "[target.'cfg(windows)'.dev-dependencies]\n\
                 web = { path = '../web', default-features = false, features = ['next'] }\n",
                "[dependencies]\n\
                 next = { package = 'axum', version = '0.8', optional = true }\n",
                &[("web", "axum", "0.8.1")],
            ),
        ] {
            let workspace = registry.workspace(app, web)?;
            let (locked, resolved) = registry.versions(&workspace, &["--offline", "--locked"])?;
            let mut versions = FrameworkVersions::new();
            for (package, framework, version) in expected {
                versions
                    .entry((*package).to_owned())
                    .or_default()
                    .insert((*framework).to_owned(), version.parse()?);
            }
            let expected = versions;
            assert_eq!(resolved, expected, "{app}\n{web}");
            assert_eq!(locked, Some(resolved), "{app}\n{web}");
        }
        Ok(())
    }

    #[test]
    fn optional_axum_is_left_to_cargo_unless_a_member_requires_it() -> TestResult {
        let registry = Registry::new()?;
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
            let workspace = registry.workspace(app, OPTIONAL_AXUM)?;
            let (locked, resolved) = registry.versions(&workspace, &["--offline", "--locked"])?;
            assert_eq!(locked, None, "{app}");
            let resolved = resolved.get("web").map(|web| web["axum"].to_string());
            assert_eq!(resolved.as_deref(), resolved_axum, "{app}");
        }
        Ok(())
    }

    #[test]
    fn members_with_a_windows_verbatim_path_match_their_path_dependencies() -> TestResult {
        let registry = Registry::new()?;
        let app = "[dependencies]\nweb = { path = '../web', features = ['server'] }\n";
        let workspace = registry.workspace(app, OPTIONAL_AXUM)?;
        let lock = read_toml(&workspace.path().join("Cargo.lock")).ok_or("unreadable lock")?;
        let mut members = registry.metadata(&workspace, &["--no-deps"])?;
        for member in &mut members.packages {
            member.manifest_path = format!(r"\\?\{}", member.manifest_path).into();
        }
        let axum = BTreeMap::from([("axum".to_owned(), Version::new(0, 8, 1))]);
        let expected = FrameworkVersions::from([("web".to_owned(), axum)]);
        assert_eq!(
            locked_versions(&members, &lock, &FRAMEWORKS),
            Some(expected)
        );
        Ok(())
    }

    #[test]
    fn requirement_with_two_locked_candidates_is_left_to_cargo() -> TestResult {
        let registry = Registry::new()?;
        let manifest = |dev: &str| {
            format!("[dependencies]\naxum = '0.7'\n[dev-dependencies]\naxum = '{dev}'\n")
        };
        let workspace = registry.workspace(&manifest("0.8"), "")?;
        let path = workspace.path().join("app/Cargo.toml");
        let changed = fs::read_to_string(&path)?.replace(&manifest("0.8"), &manifest(">=0.7"));
        fs::write(path, changed)?;
        let (locked, resolved) = registry.versions(&workspace, &["--offline"])?;
        assert_eq!(resolved["app"]["axum"], Version::new(0, 7, 9));
        assert_eq!(locked, None);
        Ok(())
    }
}
