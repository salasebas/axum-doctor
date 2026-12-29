use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::hardcoded_bind;

use super::helpers::{base, find_lines, source_file_scan_rule, RuleSpec};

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
                explanation: "Reports axum::serve calls that do not appear to use graceful shutdown.",
                remediation: "Add graceful shutdown handling to axum::serve so in-flight requests can finish during termination.",
            },
            check_missing_graceful_shutdown,
        ),
        source_file_scan_rule(
            hardcoded_bind::spec("AXD1004"),
            check_hardcoded_bind,
        ).opt_in(),
    ]
}

pub(super) fn check_missing_graceful_shutdown(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    find_lines(context, |line| line.contains("axum::serve"))
        .into_iter()
        .filter(|(file, _, _)| !file.production_text().contains("with_graceful_shutdown"))
        .map(|(file, line, text)| {
            base(metadata)
                .package(file.package.clone())
                .span(file.span_at(line, 1))
                .message("axum::serve is used without `.with_graceful_shutdown(...)`.")
                .evidence("source_call", text.trim())
                .help("Add a shutdown future that handles Ctrl+C and SIGTERM before awaiting the server.")
                .fingerprint(format!("AXD1003:{}:{}:serve", file.package, file.relative_path))
                .build()
        })
        .collect()
}

pub(super) fn check_hardcoded_bind(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .production_files()
        .flat_map(|file| hardcoded_bind::check(metadata, file.rust_source()))
        .collect()
}
