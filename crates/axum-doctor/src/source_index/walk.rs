use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};
use ignore::WalkBuilder;

use crate::config::DoctorConfig;
use crate::model::{FileOverlay, PackageInfo, SourceIndex};
use crate::path_filter::PathFilter;
use crate::{DoctorError, DoctorResult};

use super::facts::read_source_file;
use super::overlay::{package_overlays, SourceBoundary};
use super::suppressions::parse_suppressions;

pub(super) fn scan_package(
    package: &PackageInfo,
    config: &DoctorConfig,
    overlays: &[FileOverlay],
    index: &mut SourceIndex,
) -> DoctorResult<()> {
    let filter = PathFilter::new(
        filter_root(package, config),
        &config.paths.include,
        &config.paths.exclude,
    )?;
    let boundary = SourceBoundary::new(filter_root(package, config), &package.package_root)?;
    let package_overlays = package_overlays(package, overlays, &boundary)?;
    let mut seen_paths = BTreeSet::new();
    let mut builder = WalkBuilder::new(&package.package_root);
    builder
        .standard_filters(config.respect_gitignore)
        .git_ignore(config.respect_gitignore)
        .git_global(config.respect_gitignore)
        .git_exclude(config.respect_gitignore)
        .hidden(false);

    for entry in builder.build() {
        let entry = entry.map_err(|source| DoctorError::Io {
            message: format!("failed to walk `{}`", package.package_root),
            source: source.to_string(),
        })?;
        let path = match Utf8PathBuf::from_path_buf(entry.path().to_path_buf()) {
            Ok(path) => path,
            Err(path) => {
                return Err(DoctorError::Io {
                    message: format!("path is not valid UTF-8: {}", path.display()),
                    source: String::new(),
                });
            }
        };

        if !path.is_file() || path.extension() != Some("rs") || !filter.should_scan(&path) {
            continue;
        }

        if !boundary.source_path_is_inside_workspace(&path)? {
            continue;
        }

        seen_paths.insert(path.clone());
        let file = read_source_file(package, &path, package_overlays.get(&path).copied())?;
        index.suppressions.extend(parse_suppressions(&file));
        index.files.push(file);
    }

    for (path, overlay) in package_overlays {
        if seen_paths.contains(&path)
            || path.extension() != Some("rs")
            || !filter.should_scan(&path)
        {
            continue;
        }
        let file = read_source_file(package, &path, Some(overlay))?;
        index.suppressions.extend(parse_suppressions(&file));
        index.files.push(file);
    }

    Ok(())
}

fn filter_root<'a>(package: &'a PackageInfo, config: &'a DoctorConfig) -> &'a Utf8Path {
    if config.origin.workspace_root.as_str().is_empty() {
        &package.package_root
    } else {
        &config.origin.workspace_root
    }
}
