use crate::model::{Diagnostic, SourceFile};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::env_secret_fallback;

use super::helpers::source_file_scan_rule;

pub(super) fn security_rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![source_file_scan_rule(
        env_secret_fallback::spec("AXD9002"),
        check_env_secret_fallback,
    )
    .opt_in()]
}

pub(super) fn check_env_secret_fallback(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .production_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| env_secret_fallback::check(metadata, file, syntax))
        .collect()
}
