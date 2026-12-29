use crate::SourceSpan;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Dockerfile uses latest tag",
        category: Category::Deployment,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["deployment", "docker"],
        explanation: "Reports Dockerfiles that use the floating latest image tag.",
        remediation: "Pin Docker base images to explicit versions or digests.",
    }
}

#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, text: &str) -> Vec<Diagnostic> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| line.trim_start().starts_with("FROM ") && line.contains(":latest"))
        .map(|(index, line)| {
            let line_number = index + 1;
            metadata
                .diagnostic_builder()
                .span(SourceSpan::new("Dockerfile", line_number, 1))
                .message("Dockerfile base image uses the `latest` tag.")
                .evidence("dockerfile", line.trim())
                .help("Pin base images to a specific version or digest for reproducible builds.")
                .fingerprint(format!("{}:Dockerfile:{line_number}", metadata.id))
                .build()
        })
        .collect()
}
