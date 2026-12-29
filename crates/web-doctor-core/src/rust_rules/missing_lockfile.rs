use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "No Cargo.lock for application package",
        category: Category::Project,
        severity: Severity::Warn,
        confidence: Confidence::Medium,
        tags: &["project", "ci"],
        explanation: "Reports application packages without a Cargo.lock file for reproducible builds.",
        remediation: "Commit Cargo.lock for application packages so CI and deployments resolve the same dependency graph.",
    }
}

#[must_use]
pub fn check<'a, M>(
    metadata: &RuleMetadata<M>,
    lockfile: Lockfile,
    binaries: impl IntoIterator<Item = &'a str>,
) -> Vec<Diagnostic> {
    if lockfile == Lockfile::Present {
        return Vec::new();
    }
    binaries
        .into_iter()
        .map(|package| {
            metadata
                .diagnostic_builder()
                .package(package)
                .message("Application package has a binary target, but the workspace has no Cargo.lock.")
                .evidence("workspace", "Cargo.lock missing")
                .help("Commit Cargo.lock for deployable Rust applications so CI and production resolve the same dependency graph.")
                .fingerprint(format!("{}:{}:missing-lockfile", metadata.id, package))
                .build()
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lockfile {
    Present,
    Missing,
}
