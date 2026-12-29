use camino::Utf8PathBuf;
use ignore::WalkBuilder;

use crate::config::{DoctorConfig, IncludeBase};
use crate::model::{PackageInfo, SourceIndex};
use crate::path_filter::PathFilter;
use crate::{DoctorError, DoctorResult};

use super::facts::read_source_file;
use super::overlay::{PackageOverlays, SourceBoundary};
use super::suppressions::parse_suppressions;

pub(super) fn scan_package(
    package: &PackageInfo,
    config: &DoctorConfig,
    include_base: IncludeBase,
    mut overlays: PackageOverlays<'_>,
    boundary: &SourceBoundary<'_>,
    index: &mut SourceIndex,
) -> DoctorResult<()> {
    let include_root = match include_base {
        IncludeBase::Package => &package.package_root,
        IncludeBase::Workspace => &config.origin.workspace_root,
    };
    let filter = PathFilter::new(
        include_root,
        &config.origin.workspace_root,
        &config.paths.include,
        &config.paths.exclude,
    )?;
    let mut builder = WalkBuilder::new(&package.package_root);
    let member_roots = boundary.member_roots.clone();
    builder
        .filter_entry(move |entry| entry.depth() == 0 || !member_roots.contains(entry.path()))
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

        if !boundary.owns_source(package, &path)? {
            continue;
        }

        let file = read_source_file(package, &path, overlays.remove(&path))?;
        index.suppressions.extend(parse_suppressions(&file));
        index.files.push(file);
    }

    for (path, overlay) in overlays {
        if path.extension() != Some("rs") || !filter.should_scan(&path) {
            continue;
        }
        let file = read_source_file(package, &path, Some(overlay))?;
        index.suppressions.extend(parse_suppressions(&file));
        index.files.push(file);
    }

    Ok(())
}
