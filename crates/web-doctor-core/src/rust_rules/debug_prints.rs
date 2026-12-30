use std::ops::Range;

use proc_macro2::LineColumn;

use super::{macro_calls, Source};
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "println/eprintln in server code",
        category: Category::Observability,
        severity: Severity::Info,
        confidence: Confidence::High,
        tags: &["observability"],
        explanation: "Reports println! or eprintln! calls in request handlers and server startup or shutdown code.",
        remediation: "Replace the print with a structured tracing event.",
    }
}

/// Reports prints whose start falls in a server code range. Each range runs
/// from a syntax span's start up to, but excluding, its end.
#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    syntax: &syn::File,
    server_ranges: &[Range<LineColumn>],
) -> Vec<Diagnostic> {
    if server_ranges.is_empty() {
        return Vec::new();
    }
    let calls = macro_calls::production_calls(file, syntax, &["println", "eprintln"])
        .into_iter()
        .filter(|position| server_ranges.iter().any(|range| range.contains(position)));
    macro_calls::diagnostics(metadata, file, calls)
        .map(|diagnostic| {
            diagnostic
                .message("Server code logs with `println!` or `eprintln!`.")
                .help("Use tracing macros so logs carry structured fields and respect runtime filters.")
                .build()
        })
        .collect()
}
