use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use ignore::WalkBuilder;

use crate::config::{DoctorConfig, IncludeBase};
use crate::model::{PackageInfo, SourceIndex};
use crate::path_filter::PathFilter;
use crate::{DoctorError, DoctorResult};

use super::facts::read_source_views;
use super::overlay::{SourceBoundary, SourceOverlay};
use super::suppressions::parse_suppressions;

pub(super) fn scan_package(
    package: &PackageInfo,
    config: &DoctorConfig,
    include_base: IncludeBase,
    overlays: Vec<SourceOverlay<'_>>,
    boundary: &SourceBoundary<'_>,
    index: &mut SourceIndex,
) -> DoctorResult<()> {
    let include_root = match include_base {
        IncludeBase::Package => &package.package_root,
        IncludeBase::Workspace => &config.origin.workspace_root,
    };
    let filter = Arc::new(PathFilter::new(
        include_root,
        &config.origin.workspace_root,
        &config.paths.include,
        &config.paths.exclude,
    )?);
    let is_scanned = |path: &Utf8Path| path.extension() == Some("rs") && filter.should_scan(path);
    let mut sources = BTreeMap::<Utf8PathBuf, BTreeSet<Utf8PathBuf>>::new();
    let mut builder = WalkBuilder::new(&package.package_root);
    let member_roots = boundary.member_roots.clone();
    let dir_filter = Arc::clone(&filter);
    builder
        .filter_entry(move |entry| {
            let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
            entry.depth() == 0
                || !member_roots.contains(entry.path())
                    && (!is_dir || dir_filter.may_scan_below(entry.path()))
        })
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

        if !is_scanned(&path)
            || !(entry.file_type().is_some_and(|ty| ty.is_file()) || path.is_file())
        {
            continue;
        }

        if let Some(real_path) = boundary.real_path(package, &path)? {
            sources.entry(real_path).or_default().insert(path);
        }
    }

    let mut edited = BTreeMap::new();
    for source in overlays {
        if is_scanned(&source.path) {
            sources
                .entry(source.real_path.clone())
                .or_default()
                .insert(source.path);
        }
        edited.insert(source.real_path, source.overlay);
    }

    let collect_identifiers = cfg!(feature = "unstable-api") || config.rule_enabled("AXD9001");
    for (real_path, paths) in sources {
        let overlay = edited.remove(&real_path);
        let views = read_source_views(
            package,
            &config.origin.workspace_root,
            &real_path,
            paths,
            overlay,
            collect_identifiers,
        )?;
        if let Some(file) = views.first() {
            index
                .suppressions
                .extend(parse_suppressions(&file.relative_path, &file.text));
        }
        index.files.extend(views);
    }

    Ok(())
}
