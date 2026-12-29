use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Workspace resolver not configured",
        category: Category::Project,
        severity: Severity::Info,
        confidence: Confidence::High,
        tags: &["project"],
        explanation: "Reports workspaces that do not set an explicit Cargo feature resolver.",
        remediation: "Set workspace.resolver to 2 in the workspace manifest.",
    }
}

#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, resolver: Option<&str>) -> Vec<Diagnostic> {
    if resolver.is_some() {
        return Vec::new();
    }
    vec![metadata
        .diagnostic_builder()
        .message("Workspace manifest does not set an explicit resolver.")
        .evidence("Cargo.toml", "workspace.resolver missing")
        .help("Set `[workspace] resolver = \"2\"` to make feature resolution explicit.")
        .fingerprint(format!("{}:workspace:resolver-missing", metadata.id))
        .build()]
}
