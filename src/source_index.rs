mod facts;
mod overlay;
mod suppressions;
mod walk;

use crate::config::DoctorConfig;
use crate::model::{FileOverlay, PackageInfo, SourceIndex};
use crate::DoctorResult;

use self::walk::scan_package;

/// Build a source index for selected packages.
#[allow(dead_code)]
pub fn build_source_index(
    packages: &[&PackageInfo],
    config: &DoctorConfig,
) -> DoctorResult<SourceIndex> {
    build_source_index_with_overlays(packages, config, &[])
}

/// Build a source index while applying in-memory file overlays.
pub fn build_source_index_with_overlays(
    packages: &[&PackageInfo],
    config: &DoctorConfig,
    overlays: &[FileOverlay],
) -> DoctorResult<SourceIndex> {
    let mut index = SourceIndex::default();
    for package in packages {
        scan_package(package, config, overlays, &mut index)?;
    }
    index.files.sort_by(|left, right| {
        left.package
            .cmp(&right.package)
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });
    index.suppressions.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.start_line.cmp(&right.start_line))
            .then_with(|| left.rule_id.cmp(&right.rule_id))
    });
    Ok(index)
}
