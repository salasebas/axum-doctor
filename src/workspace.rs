use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use cargo_metadata::{Metadata, MetadataCommand, Node, Package, PackageId};
use semver::Version;

use crate::model::{DependencyIndex, PackageInfo, TargetInfo, WorkspaceInfo};
use crate::{DoctorError, DoctorResult};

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

/// Discover the workspace and dependency graph.
pub fn discover_workspace(
    options: &DiscoverOptions,
) -> DoctorResult<(WorkspaceInfo, DependencyIndex)> {
    let metadata_without_deps = cargo_metadata_without_deps(options)?;
    let preflight_workspace_root = metadata_without_deps.workspace_root;
    let cargo_lock_exists = preflight_workspace_root.join("Cargo.lock").exists();

    let metadata = cargo_metadata(options)?;
    let workspace_root = metadata.workspace_root.clone();
    if preflight_workspace_root != workspace_root {
        return Err(DoctorError::Discovery {
            message: "cargo metadata workspace root changed after dependency resolution"
                .to_string(),
            source: Some(format!(
                "preflight root `{preflight_workspace_root}`, full metadata root `{workspace_root}`"
            )),
        });
    }

    let manifest_path = workspace_root.join("Cargo.toml");
    let workspace_member_ids: BTreeSet<_> = metadata.workspace_members.iter().cloned().collect();
    let axum_versions = axum_versions_by_package(&metadata);

    let packages = metadata
        .packages
        .iter()
        .filter(|package| workspace_member_ids.contains(&package.id))
        .map(|package| package_info(package, &axum_versions))
        .collect::<DoctorResult<Vec<_>>>()?;

    let selected_packages = select_packages(&packages, options)?;
    let workspace_resolver = workspace_resolver(&manifest_path)?;
    let dependencies = dependency_index(&metadata);

    Ok((
        WorkspaceInfo {
            root: workspace_root,
            manifest_path,
            packages,
            selected_packages,
            cargo_lock_exists,
            workspace_resolver,
        },
        dependencies,
    ))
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
    axum_versions: &BTreeMap<String, Version>,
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
    let axum_version = axum_versions.get(&package.name.to_string()).cloned();

    Ok(PackageInfo {
        name: package.name.to_string(),
        version: package.version.to_string(),
        manifest_path,
        package_root,
        targets,
        direct_dependencies,
        depends_on_axum: axum_version.is_some()
            || package
                .dependencies
                .iter()
                .any(|dependency| dependency.name == "axum"),
        axum_version,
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
        .filter(|package| options.all || options.workspace || package.depends_on_axum)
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

fn axum_versions_by_package(metadata: &Metadata) -> BTreeMap<String, Version> {
    let mut versions = parsed_axum_versions_by_package(metadata);
    versions.extend(resolved_axum_versions_by_package(metadata));
    versions
}

fn resolved_axum_versions_by_package(metadata: &Metadata) -> BTreeMap<String, Version> {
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
            resolved_axum_version(node, &packages_by_id)
                .map(|version| (package.name.to_string(), version))
        })
        .collect()
}

fn resolved_axum_version(
    node: &Node,
    packages_by_id: &BTreeMap<PackageId, &Package>,
) -> Option<Version> {
    node.deps
        .iter()
        .filter_map(|dependency| {
            let package = packages_by_id.get(&dependency.pkg)?;
            (package.name == "axum").then(|| package.version.clone())
        })
        .max()
        .or_else(|| {
            node.dependencies
                .iter()
                .filter_map(|package_id| {
                    let package = packages_by_id.get(package_id)?;
                    (package.name == "axum").then(|| package.version.clone())
                })
                .max()
        })
}

fn parsed_axum_versions_by_package(metadata: &Metadata) -> BTreeMap<String, Version> {
    metadata
        .packages
        .iter()
        .filter_map(|package| {
            let version = package
                .dependencies
                .iter()
                .find(|dependency| dependency.name == "axum")
                .and_then(|dependency| parse_dependency_requirement(&dependency.req.to_string()));
            version.map(|version| (package.name.to_string(), version))
        })
        .collect()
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

fn workspace_resolver(manifest_path: &Utf8Path) -> DoctorResult<Option<String>> {
    let text = std::fs::read_to_string(manifest_path).map_err(|source| DoctorError::Discovery {
        message: format!("failed to read manifest `{manifest_path}`"),
        source: Some(source.to_string()),
    })?;
    let value = toml::from_str::<toml::Value>(&text).map_err(|source| DoctorError::Discovery {
        message: format!("failed to parse manifest `{manifest_path}`"),
        source: Some(source.to_string()),
    })?;
    Ok(value
        .get("workspace")
        .and_then(|workspace| workspace.get("resolver"))
        .and_then(toml::Value::as_str)
        .map(ToString::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_command_includes_locked_and_offline_flags() {
        let command = metadata_command(&DiscoverOptions {
            locked: true,
            offline: true,
            ..DiscoverOptions::default()
        })
        .cargo_command();
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert!(args.iter().any(|arg| arg == "--locked"));
        assert!(args.iter().any(|arg| arg == "--offline"));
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
