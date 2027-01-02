mod lockfile;

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::{panic, thread};

use camino::{Utf8Path, Utf8PathBuf};
use cargo_metadata::{DependencyKind, Metadata, MetadataCommand, Node, Package, PackageId};
use semver::{Version, VersionReq};

use crate::model::{DependencyIndex, PackageInfo, TargetInfo, WorkspaceInfo};
use crate::{DoctorError, DoctorResult};

/// The version of each framework that each member uses, by package and crate name.
type FrameworkVersions = BTreeMap<String, BTreeMap<String, Version>>;

/// Options that affect Cargo workspace discovery.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DiscoverOptions {
    pub manifest_path: Option<Utf8PathBuf>,
    pub package: Option<String>,
    pub workspace: bool,
    pub all: bool,
    pub exclude: Vec<String>,
    pub locked: bool,
    pub offline: bool,
}

/// A workspace whose members are known and whose dependencies may not be resolved yet.
pub(crate) struct Discovery {
    options: DiscoverOptions,
    frameworks: Vec<&'static str>,
    members: Metadata,
    cargo_lock_exists: bool,
}

impl Discovery {
    pub(crate) fn new(
        options: DiscoverOptions,
        frameworks: Vec<&'static str>,
    ) -> DoctorResult<Self> {
        let members = cargo_metadata_without_deps(&options)?;
        let cargo_lock_exists = members.workspace_root.join("Cargo.lock").exists();
        Ok(Self {
            options,
            frameworks,
            members,
            cargo_lock_exists,
        })
    }

    pub(crate) fn root(&self) -> &Utf8Path {
        &self.members.workspace_root
    }

    /// Reads the workspace from `Cargo.lock` when it answers for Cargo's resolver.
    pub(crate) fn workspace(&self) -> DoctorResult<WorkspaceInfo> {
        self.verify_workspace(self.locked_versions().as_ref())
    }

    fn locked_versions(&self) -> Option<FrameworkVersions> {
        lockfile::framework_versions(&self.members, &self.frameworks)
    }

    pub(crate) fn analyze_workspace<T>(
        &self,
        analyze: impl Fn(WorkspaceInfo) -> DoctorResult<T>,
    ) -> DoctorResult<T> {
        let versions = self.locked_versions();
        let verify = || self.verify_workspace(versions.as_ref());
        let Some(versions) = versions.as_ref().filter(|_| self.options.locked) else {
            return analyze(verify()?);
        };
        let Ok(candidate) = self.workspace_info(versions) else {
            return analyze(verify()?);
        };
        thread::scope(|scope| {
            let Ok(verification) = thread::Builder::new().spawn_scoped(scope, verify) else {
                return analyze(verify()?);
            };
            let result = analyze(candidate.clone());
            let verified = verification
                .join()
                .unwrap_or_else(|payload| panic::resume_unwind(payload))?;
            if verified == candidate {
                result
            } else {
                analyze(verified)
            }
        })
    }

    fn verify_workspace(
        &self,
        versions: Option<&FrameworkVersions>,
    ) -> DoctorResult<WorkspaceInfo> {
        let Some(locked) = versions else {
            return Ok(self.resolved()?.0);
        };
        if self.options.locked {
            let cached = DiscoverOptions {
                offline: true,
                ..self.options.clone()
            };
            match cargo_metadata(&cached) {
                Ok(metadata) => return Ok(self.read_graph(&metadata)?.0),
                Err(_) if cargo_accepts_lock(&self.options) => {}
                Err(error) if self.options.offline => return Err(error),
                Err(_) => return Ok(self.resolved()?.0),
            }
        }
        self.workspace_info(locked)
    }

    /// Resolves the dependency graph with Cargo, which can access the network.
    pub(crate) fn resolved(&self) -> DoctorResult<(WorkspaceInfo, DependencyIndex)> {
        self.read_graph(&cargo_metadata(&self.options)?)
    }

    fn read_graph(&self, metadata: &Metadata) -> DoctorResult<(WorkspaceInfo, DependencyIndex)> {
        let preflight_root = &self.members.workspace_root;
        let workspace_root = &metadata.workspace_root;
        if preflight_root != workspace_root {
            return Err(DoctorError::Discovery {
                message: "cargo metadata workspace root changed after dependency resolution"
                    .to_string(),
                source: Some(format!(
                    "preflight root `{preflight_root}`, full metadata root `{workspace_root}`"
                )),
            });
        }
        let workspace = self.workspace_info(&resolved_versions(metadata, &self.frameworks))?;
        Ok((workspace, dependency_index(metadata)))
    }

    fn workspace_info(&self, versions: &FrameworkVersions) -> DoctorResult<WorkspaceInfo> {
        let metadata = &self.members;
        let mut packages = metadata
            .packages
            .iter()
            .map(|package| package_info(package, &self.frameworks, versions))
            .collect::<DoctorResult<Vec<_>>>()?;
        packages.sort_by(|left, right| left.name.cmp(&right.name));
        let selected_packages = select_packages(&packages, &self.options)?;
        Ok(WorkspaceInfo {
            root: metadata.workspace_root.clone(),
            manifest_path: metadata.workspace_root.join("Cargo.toml"),
            packages,
            selected_packages,
            cargo_lock_exists: self.cargo_lock_exists,
        })
    }
}

/// Discover the workspace without its dependency graph.
pub(crate) fn discover_workspace(
    options: DiscoverOptions,
    frameworks: Vec<&'static str>,
) -> DoctorResult<WorkspaceInfo> {
    Discovery::new(options, frameworks)?.workspace()
}

/// Lets Cargo verify `Cargo.lock` without downloading crates or changing the lock.
///
/// `cargo update --workspace` keeps every locked version and resolves the workspace like
/// `cargo metadata` does. With `--locked`, both fail in the same comparison with the lock.
fn cargo_accepts_lock(options: &DiscoverOptions) -> bool {
    lock_command(options)
        .output()
        .is_ok_and(|output| output.status.success())
}

fn lock_command(options: &DiscoverOptions) -> Command {
    let metadata = metadata_command(options).cargo_command();
    let mut command = Command::new(metadata.get_program());
    command.args(["update", "--workspace", "--locked"]);
    if options.offline {
        command.arg("--offline");
    }
    if let Some(path) = &options.manifest_path {
        command.arg("--manifest-path").arg(path);
    }
    command
}

fn cargo_metadata(options: &DiscoverOptions) -> DoctorResult<Metadata> {
    metadata_command(options)
        .exec()
        .map_err(|source| DoctorError::Discovery {
            message: "failed to read Cargo metadata".to_string(),
            source: Some(source.to_string()),
        })
}

fn metadata_command(options: &DiscoverOptions) -> MetadataCommand {
    let mut command = MetadataCommand::new();
    if let Some(path) = options.manifest_path.as_deref() {
        command.manifest_path(path);
    }
    let cargo_options = metadata_cargo_options(options);
    if !cargo_options.is_empty() {
        command.other_options(cargo_options);
    }
    command
}

fn metadata_cargo_options(options: &DiscoverOptions) -> Vec<String> {
    let mut cargo_options = Vec::new();
    if options.locked {
        cargo_options.push("--locked".to_string());
    }
    if options.offline {
        cargo_options.push("--offline".to_string());
    }
    cargo_options
}

fn cargo_metadata_without_deps(options: &DiscoverOptions) -> DoctorResult<Metadata> {
    let mut command = metadata_command(options);
    command.no_deps();
    command.exec().map_err(|source| DoctorError::Discovery {
        message: "failed to read Cargo metadata without dependencies".to_string(),
        source: Some(source.to_string()),
    })
}

fn package_info(
    package: &Package,
    frameworks: &[&str],
    versions: &FrameworkVersions,
) -> DoctorResult<PackageInfo> {
    let manifest_path = package.manifest_path.clone();
    let package_root = manifest_path
        .parent()
        .map(Utf8Path::to_path_buf)
        .ok_or_else(|| DoctorError::Discovery {
            message: format!(
                "package `{}` has a manifest without a parent directory",
                package.name
            ),
            source: None,
        })?;
    let direct_dependencies = package
        .dependencies
        .iter()
        .map(|dependency| dependency.name.clone())
        .collect::<Vec<_>>();
    let targets = package
        .targets
        .iter()
        .map(|target| TargetInfo {
            name: target.name.clone(),
            kind: target.kind.iter().map(ToString::to_string).collect(),
            src_path: target.src_path.clone(),
        })
        .collect();
    let resolved = versions.get(package.name.as_str());
    let frameworks = frameworks
        .iter()
        .filter_map(|framework| {
            let version = resolved
                .and_then(|versions| versions.get(*framework))
                .cloned()
                .or_else(|| declared_version(package, framework));
            let is_used = version.is_some()
                || package
                    .dependencies
                    .iter()
                    .any(|dependency| dependency.name == *framework);
            let version = version.filter(|version| is_only_version(package, framework, version));
            is_used.then(|| ((*framework).to_owned(), version))
        })
        .collect();

    Ok(PackageInfo {
        name: package.name.to_string(),
        version: package.version.to_string(),
        manifest_path,
        package_root,
        targets,
        direct_dependencies,
        frameworks,
    })
}

fn select_packages(
    packages: &[PackageInfo],
    options: &DiscoverOptions,
) -> DoctorResult<Vec<String>> {
    if let Some(name) = &options.package {
        let package = packages
            .iter()
            .find(|package| package.name == *name)
            .ok_or_else(|| DoctorError::Cli {
                message: format!("package `{name}` was not found in the workspace"),
            })?;
        return Ok(vec![package.name.clone()]);
    }

    let excluded = options.exclude.iter().collect::<BTreeSet<_>>();
    let candidates = packages
        .iter()
        .filter(|package| !excluded.contains(&package.name))
        .filter(|package| options.all || options.workspace || !package.frameworks.is_empty())
        .map(|package| package.name.clone())
        .collect::<Vec<_>>();

    if candidates.is_empty() && !options.all && !options.workspace {
        return Ok(Vec::new());
    }

    if options.workspace || options.all {
        return Ok(candidates);
    }

    Ok(candidates)
}

fn resolved_versions(metadata: &Metadata, frameworks: &[&str]) -> FrameworkVersions {
    let Some(resolve) = &metadata.resolve else {
        return BTreeMap::new();
    };

    let packages_by_id = metadata
        .packages
        .iter()
        .map(|package| (package.id.clone(), package))
        .collect::<BTreeMap<PackageId, &Package>>();
    let nodes_by_id = resolve
        .nodes
        .iter()
        .map(|node| (node.id.clone(), node))
        .collect::<BTreeMap<PackageId, &Node>>();

    metadata
        .workspace_members
        .iter()
        .filter_map(|package_id| {
            let package = packages_by_id.get(package_id)?;
            let node = nodes_by_id.get(package_id)?;
            let versions = frameworks
                .iter()
                .filter_map(|framework| {
                    let version = resolved_version(node, framework, &packages_by_id)?;
                    Some(((*framework).to_owned(), version))
                })
                .collect::<BTreeMap<_, _>>();
            (!versions.is_empty()).then(|| (package.name.to_string(), versions))
        })
        .collect()
}

fn resolved_version(
    node: &Node,
    framework: &str,
    packages_by_id: &BTreeMap<PackageId, &Package>,
) -> Option<Version> {
    let version = |id: &PackageId| {
        let package = packages_by_id.get(id)?;
        (package.name == framework).then(|| package.version.clone())
    };
    node.deps
        .iter()
        .filter_map(|dependency| version(&dependency.pkg))
        .max()
        .or_else(|| node.dependencies.iter().filter_map(version).max())
}

fn declared_version(package: &Package, framework: &str) -> Option<Version> {
    package
        .dependencies
        .iter()
        .find(|dependency| dependency.name == framework)
        .and_then(|dependency| parse_dependency_requirement(&dependency.req.to_string()))
}

fn is_only_version(package: &Package, framework: &str, version: &Version) -> bool {
    package
        .dependencies
        .iter()
        .filter(|dependency| dependency.name == framework)
        .filter(|dependency| dependency.kind == DependencyKind::Normal)
        .all(|dependency| dependency.req == VersionReq::STAR || dependency.req.matches(version))
}

fn parse_dependency_requirement(requirement: &str) -> Option<Version> {
    let cleaned = requirement
        .trim()
        .trim_start_matches('^')
        .trim_start_matches('=')
        .split(',')
        .next()?
        .trim();
    if let Ok(version) = Version::parse(cleaned) {
        return Some(version);
    }
    let pieces = cleaned.split('.').collect::<Vec<_>>();
    match pieces.as_slice() {
        [major] => Version::parse(&format!("{major}.0.0")).ok(),
        [major, minor] => Version::parse(&format!("{major}.{minor}.0")).ok(),
        _ => None,
    }
}

fn dependency_index(metadata: &Metadata) -> DependencyIndex {
    let mut versions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for package in &metadata.packages {
        versions
            .entry(package.name.to_string())
            .or_default()
            .insert(package.version.to_string());
    }
    DependencyIndex { versions }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_commands_include_the_manifest_and_policy_flags() {
        let options = DiscoverOptions {
            manifest_path: Some("app/Cargo.toml".into()),
            locked: true,
            offline: true,
            ..DiscoverOptions::default()
        };
        for command in [
            metadata_command(&options).cargo_command(),
            lock_command(&options),
        ] {
            let args = command.get_args().collect::<Vec<_>>();
            for flag in ["--locked", "--offline", "app/Cargo.toml"] {
                assert!(args.iter().any(|arg| *arg == flag), "{flag}: {args:?}");
            }
        }
    }

    #[test]
    fn metadata_command_omits_policy_flags_by_default() {
        let command = metadata_command(&DiscoverOptions::default()).cargo_command();
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert!(!args.iter().any(|arg| arg == "--locked"));
        assert!(!args.iter().any(|arg| arg == "--offline"));
    }
}
