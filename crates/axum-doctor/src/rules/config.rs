use crate::model::{Diagnostic, SourceFile};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::{hardcoded_secret, HandlerRule};

use super::helpers::{handler_body_diagnostics, handler_body_rule, source_file_scan_rule};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        handler_body_rule(
            HandlerRule::Environment.spec("AXD7002"),
            check_env_inside_handler,
        )
        .opt_in(),
        source_file_scan_rule(hardcoded_secret::spec("AXD7003"), check_hardcoded_secret).opt_in(),
    ]
}

pub(super) fn check_env_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        HandlerRule::Environment,
        "This handler reads environment variables while processing a request.",
        "Read and validate the configuration at startup, then share it through Axum's `State` extractor.",
    )
}

pub(super) fn check_hardcoded_secret(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .production_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| hardcoded_secret::check(metadata, file, syntax))
        .collect()
}
