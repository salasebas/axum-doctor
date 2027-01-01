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
        explanation: "Reports files that syntax checks skipped after a parse error.",
        remediation:
            "Fix the syntax error. For valid Rust, exclude the file or lower this rule's severity.",
    }
}

/// Locate a [`syn::parse_file`] error in the file.
///
/// `syn` reports the first line when the input ends too early, so this returns
/// the end of the code instead.
#[must_use]
pub fn span(file: Source<'_>, error: &syn::Error) -> SourceSpan {
    let start = error.span().start();
    let (line, column) = if (start.line, start.column) == (1, 0)
        && error.to_string().starts_with("unexpected end of input")
    {
        let code = file.text.trim_end();
        let last_line = code.lines().last().unwrap_or_default();
        (code.lines().count().max(1), last_line.chars().count())
    } else {
        (start.line, start.column)
    };
    SourceSpan::new(file.path, line, column + 1)
}

/// Report a file that [`syn::parse_file`] rejected.
#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, file: Source<'_>, error: &syn::Error) -> Diagnostic {
    metadata
        .diagnostic_builder()
        .package(file.package)
        .span(span(file, error))
        .message(format!(
            "Syntax checks skipped this file after a parse error: {error}."
        ))
        .evidence("parse_error", error.to_string())
        .help("Run `cargo check` and fix any syntax errors it reports.")
        .help(format!(
            "If the file is valid, exclude it from the scan or set {} to `warn` or `off`.",
            metadata.id
        ))
        .build()
}
