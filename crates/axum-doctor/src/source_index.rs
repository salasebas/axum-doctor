mod facts;
mod local_values;
mod overlay;
mod production;
mod scopes;
mod serve_calls;
mod server_code;
mod suppressions;
mod walk;

use crate::config::{DoctorConfig, IncludeBase};
use crate::model::{FileOverlay, SourceIndex, WorkspaceInfo};
use crate::DoctorResult;

pub(crate) use self::facts::{function_start, imports_of};
pub(crate) use self::production::{call_span, production_args, ungrouped_expression};

pub(crate) use self::local_values::LocalValues;
pub(crate) use self::serve_calls::ServeCall;

use self::overlay::SourceBoundary;
use self::walk::scan_package;

/// Build a source index while applying in-memory file overlays.
pub(crate) fn build_source_index_with_overlays(
    workspace: &WorkspaceInfo,
    config: &DoctorConfig,
    include_base: IncludeBase,
    overlays: &[FileOverlay],
) -> DoctorResult<SourceIndex> {
    let mut index = SourceIndex::default();
    let boundary = SourceBoundary::new(workspace)?;
    let selected = workspace.selected().collect::<Vec<_>>();
    let overlay_root = match selected.as_slice() {
        [package] => &package.package_root,
        _ => &workspace.root,
    };
    let mut overlays = boundary.group_overlays(overlay_root, overlays)?;
    for package in selected {
        scan_package(
            package,
            config,
            include_base,
            overlays.remove(&package.package_root).unwrap_or_default(),
            &boundary,
            &mut index,
        )?;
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
