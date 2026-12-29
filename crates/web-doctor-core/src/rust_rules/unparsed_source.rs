use super::Source;
use crate::{
    Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity, SourceSpan,
};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Unparsed source file",
        category: Category::Project,
        severity: Severity::Error,
        confidence: Confidence::High,
        tags: &["project", "syntax"],
        explanation: "Reports source files that could not be parsed, so checks that read their syntax had to skip them.",
        remediation: "Fix the syntax error. If the file is valid Rust that the parser does not support, exclude it or lower this rule's severity.",
    }
}

/// Report a file that [`syn::parse_file`] rejected, at the parser's position.
#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, file: Source<'_>, error: &syn::Error) -> Diagnostic {
    let start = error.span().start();
    metadata
        .diagnostic_builder()
        .package(file.package)
        .span(SourceSpan::new(file.path, start.line, start.column + 1))
        .message(format!(
            "Checks that read syntax skipped this file because it could not be parsed: {error}."
        ))
        .evidence("parse_error", error.to_string())
        .help("Run `cargo check` to see whether the compiler also rejects this file, and fix the error if it does.")
        .help(format!(
            "If the file is valid, exclude it from the scan or set {} to `warn` or `off`.",
            metadata.id
        ))
        .build()
}
