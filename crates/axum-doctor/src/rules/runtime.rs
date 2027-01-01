use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{base, source_file_scan_rule, source_range, RuleSpec};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        source_file_scan_rule(
            RuleSpec {
                id: "AXD1003",
                title: "Missing graceful shutdown",
                category: Category::Runtime,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["runtime", "shutdown"],
                explanation: "Without graceful shutdown, stopping the server can interrupt requests in progress.",
                remediation: "Pass a shutdown future to `.with_graceful_shutdown(...)` before awaiting `axum::serve`.",
            },
            check_missing_graceful_shutdown,
        )
        .opt_in(),
    ]
}

pub(super) fn check_missing_graceful_shutdown(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .production_files()
        .flat_map(|file| {
            file.serve_calls.iter().filter(|call| !call.graceful_shutdown || call.awaited_without_shutdown).map(|call| {
                base(metadata)
                    .package(file.package.clone())
                    .range(source_range(file, call.span))
                    .message("This `axum::serve` call has no visible shutdown signal.")
                    .help("Call `.with_graceful_shutdown(...)` with a future that resolves on Ctrl+C or SIGTERM.")
                    .evidence("source_call", "axum::serve")
                    .build()
            })
        })
        .collect()
}
