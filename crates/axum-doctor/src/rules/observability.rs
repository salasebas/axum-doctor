use crate::model::{Diagnostic, SourceFile};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::{dbg_macro, debug_prints, missing_tracing_subscriber};

use super::helpers::{route_count, selected_axum_packages, source_file_scan_rule};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        source_file_scan_rule(
            missing_tracing_subscriber::spec("AXD4001"),
            check_missing_tracing_subscriber,
        )
        .opt_in(),
        source_file_scan_rule(debug_prints::spec("AXD4003"), check_debug_prints),
        source_file_scan_rule(dbg_macro::spec("AXD4004"), check_dbg_macro),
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
                    .production_files()
                    .filter(|file| file.package == pkg.name)
                    .map(SourceFile::production_text),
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
        .production_files()
        .filter_map(|file| {
            let (source, syntax) = file.parsed_source()?;
            let handlers = file
                .production_functions()
                .filter(|function| function.is_handler)
                .map(|function| function.range.clone());
            let ranges = handlers
                .chain(file.server_ranges.iter().cloned())
                .collect::<Vec<_>>();
            Some(debug_prints::check(metadata, source, syntax, &ranges))
        })
        .flatten()
        .collect()
}

pub(super) fn check_dbg_macro(
    context: &RuleContext<'_>,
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
