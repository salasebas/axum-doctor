use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::{debug_prints, missing_tracing_subscriber};

use super::helpers::{route_count, selected_axum_packages, source_file_scan_rule};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        source_file_scan_rule(
            missing_tracing_subscriber::spec("AXD4001"),
            check_missing_tracing_subscriber,
        ),
        source_file_scan_rule(debug_prints::spec("AXD4003"), check_debug_prints),
    ]
}

pub(super) fn check_missing_tracing_subscriber(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter_map(|pkg| {
            missing_tracing_subscriber::check(
                metadata,
                &pkg.name,
                context
                    .project
                    .source_index
                    .package_files(&pkg.name)
                    .map(|file| file.text.as_str()),
            )
        })
        .collect()
}

pub(super) fn check_debug_prints(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .files
        .iter()
        .flat_map(|file| debug_prints::check(metadata, file.rust_source()))
        .collect()
}
