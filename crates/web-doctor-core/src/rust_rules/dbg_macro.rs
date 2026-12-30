use super::{macro_calls, Source};
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "dbg! in production code",
        category: Category::Observability,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["observability"],
        explanation:
            "Reports dbg! calls outside test code. The macro also prints in release builds.",
        remediation: "Remove the dbg! call or replace it with a structured tracing event.",
    }
}

#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    syntax: &syn::File,
) -> Vec<Diagnostic> {
    let calls = macro_calls::production_calls(file, syntax, &["dbg"]);
    macro_calls::diagnostics(metadata, file, calls)
        .map(|diagnostic| {
            diagnostic
                .message("`dbg!` was found in production code.")
                .help("Remove temporary debugging, or use a tracing event for data you need in production.")
                .build()
        })
        .collect()
}
