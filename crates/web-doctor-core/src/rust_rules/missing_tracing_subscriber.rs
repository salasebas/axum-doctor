use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Missing tracing subscriber initialization",
        category: Category::Observability,
        severity: Severity::Warn,
        confidence: Confidence::Medium,
        tags: &["observability", "tracing"],
        explanation: "Reports applications that do not appear to initialize a tracing subscriber.",
        remediation:
            "Initialize tracing_subscriber or an equivalent subscriber before serving requests.",
    }
}

#[must_use]
pub fn check<'a, M>(
    metadata: &RuleMetadata<M>,
    package: &str,
    sources: impl IntoIterator<Item = &'a str>,
) -> Option<Diagnostic> {
    let markers = [
        "tracing_subscriber::fmt::init",
        "tracing_subscriber::registry",
        ".with_env_filter",
        ".init()",
    ];
    if sources
        .into_iter()
        .any(|text| markers.iter().any(|pattern| text.contains(pattern)))
    {
        return None;
    }
    Some(
        metadata
            .diagnostic_builder()
            .package(package)
            .message("No tracing subscriber initialization was detected.")
            .evidence("source", "missing tracing_subscriber init")
            .help("Initialize tracing_subscriber in the binary before serving requests.")
            .fingerprint(format!(
                "{}:{}:missing-tracing-subscriber",
                metadata.id, package
            ))
            .build(),
    )
}
