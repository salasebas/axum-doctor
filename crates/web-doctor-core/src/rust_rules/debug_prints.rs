use super::Source;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "println/eprintln/dbg in application code",
        category: Category::Observability,
        severity: Severity::Info,
        confidence: Confidence::High,
        tags: &["observability"],
        explanation: "Reports println!, eprintln!, or dbg! calls in application source.",
        remediation:
            "Replace debug printing with structured tracing or remove the temporary output.",
    }
}

#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, file: Source<'_>) -> Vec<Diagnostic> {
    if file.path.as_str().contains("/tests/") {
        return Vec::new();
    }
    file.text
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            line.contains("println!(") || line.contains("eprintln!(") || line.contains("dbg!(")
        })
        .map(|(index, text)| {
            let line = index + 1;
            metadata
                .diagnostic_builder()
                .package(file.package)
                .span(crate::SourceSpan::new(file.path, line, 1))
                .message("Debug-style printing was found in application source.")
                .evidence("source", text.trim())
                .help("Use tracing macros so logs carry structured fields and respect runtime filters.")
                .fingerprint(format!("{}:{}:{}:{line}", metadata.id, file.package, file.path))
                .build()
        })
        .collect()
}
