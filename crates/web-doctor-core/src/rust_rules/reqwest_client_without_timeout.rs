use super::Function;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "reqwest client without timeout",
        category: Category::HttpClient,
        severity: Severity::Warn,
        confidence: Confidence::Medium,
        tags: &["http-client", "reqwest"],
        explanation: "Reports reqwest client builders that do not appear to configure a timeout.",
        remediation: "Configure explicit reqwest timeouts appropriate for outbound dependencies.",
    }
}

#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, function: Function<'_>) -> Option<Diagnostic> {
    if !function.body.contains("Client::builder()") || function.body.contains(".timeout(") {
        return None;
    }
    Some(
        metadata
            .diagnostic_builder()
            .package(function.package)
            .span(crate::SourceSpan::new(
                function.path,
                function.start_line,
                1,
            ))
            .message("reqwest Client::builder() is used without a visible timeout.")
            .evidence("function", function.name)
            .help("Set a client timeout so outbound calls cannot hang indefinitely.")
            .fingerprint(format!(
                "{}:{}:{}:{}",
                metadata.id, function.package, function.path, function.name
            ))
            .build(),
    )
}
