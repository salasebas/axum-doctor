use std::ops::RangeInclusive;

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

/// Reports prints on the one-based lines that the analyzer knows run in a
/// server. Prints elsewhere may be intentional command output.
#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    syntax: &syn::File,
    server_lines: &[RangeInclusive<usize>],
) -> Vec<Diagnostic> {
    if server_lines.is_empty() {
        return Vec::new();
    }
    macro_calls::production_calls(file, syntax, &["println", "eprintln"])
        .into_iter()
        .filter(|(line, _)| server_lines.iter().any(|lines| lines.contains(line)))
        .map(|position| {
            macro_calls::diagnostic(metadata, file, position)
                .message("Server code logs with `println!` or `eprintln!`.")
                .help("Use tracing macros so logs carry structured fields and respect runtime filters.")
                .build()
        })
        .collect()
}
