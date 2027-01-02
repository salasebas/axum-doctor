use crate::model::{Diagnostic, SourceFile};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::dbg_macro;

use super::helpers::source_file_scan_rule;

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![source_file_scan_rule(dbg_macro::spec("AXD4004"), check_dbg_macro).before_release()]
}

pub(super) fn check_dbg_macro(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .production_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| dbg_macro::check(metadata, file, syntax))
        .collect()
}
