use camino::Utf8Path;

use crate::SourceSpan;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Dockerfile runs debug build",
        category: Category::Deployment,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["deployment", "docker"],
        explanation: "Reports Dockerfiles that run or build debug artifacts.",
        remediation: "Build and run release artifacts in Docker images intended for deployment.",
    }
}

#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, path: &Utf8Path, text: &str) -> Vec<Diagnostic> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| line.contains("cargo build") && !line.contains("--release"))
        .map(|(index, line)| {
            let line_number = index + 1;
            metadata
                .diagnostic_builder()
                .span(SourceSpan::new(path, line_number, 1))
                .message("Dockerfile appears to run a debug cargo build.")
                .evidence("dockerfile", line.trim())
                .help("Use `cargo build --release` or another optimized production build path.")
                .fingerprint(format!("{}:{path}:{line_number}", metadata.id))
                .build()
        })
        .collect()
}
