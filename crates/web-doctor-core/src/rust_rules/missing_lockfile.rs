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
        explanation: "Reports binary packages whose workspace lacks Cargo.lock.",
        remediation: "Commit Cargo.lock to pin dependency versions across builds.",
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
                .message("This package builds a binary, but its workspace has no Cargo.lock.")
                .evidence("workspace", "Cargo.lock missing")
                .help("Commit Cargo.lock so CI and production use the same dependency versions.")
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
