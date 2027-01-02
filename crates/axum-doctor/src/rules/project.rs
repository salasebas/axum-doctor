use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::{missing_lockfile, suppression_missing_reason, unparsed_source};

use super::helpers::{base, source_file_scan_rule, workspace_rule, RuleSpec};

pub(crate) const UNPARSED_SOURCE: &str = "AXD0008";

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        workspace_rule(
            RuleSpec {
                id: "AXD0001",
                title: "No Axum app detected",
                category: Category::Project,
                severity: Severity::Info,
                confidence: Confidence::High,
                tags: &["project"],
                explanation: "Reports workspaces where no member depends directly on `axum`.",
                remediation:
                    "Check the workspace path and the app's `axum` dependency in `Cargo.toml`.",
            },
            check_no_axum,
        ),
        workspace_rule(missing_lockfile::spec("AXD0003"), check_missing_lockfile).before_release(),
        workspace_rule(
            suppression_missing_reason::spec("AXD0006"),
            check_suppression_missing_reason,
        ),
        source_file_scan_rule(
            unparsed_source::spec(UNPARSED_SOURCE),
            check_unparsed_source,
        ),
    ]
}

pub(super) fn check_no_axum(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    if context
        .project
        .workspace
        .packages
        .iter()
        .all(|package| package.frameworks.is_empty())
    {
        vec![base(metadata)
            .message("No workspace member depends directly on `axum`.")
            .evidence(
                "cargo_metadata",
                "no direct `axum` dependency in workspace packages",
            )
            .help(metadata.remediation)
            .fingerprint("AXD0001:workspace:no-axum")
            .build()]
    } else {
        Vec::new()
    }
}

pub(super) fn check_missing_lockfile(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let lockfile = if context.project.workspace.cargo_lock_exists {
        missing_lockfile::Lockfile::Present
    } else {
        missing_lockfile::Lockfile::Missing
    };
    let binaries = context
        .project
        .workspace
        .selected()
        .filter(|pkg| !pkg.frameworks.is_empty())
        .filter(|pkg| pkg.has_binary_target())
        .map(|pkg| pkg.name.as_str());
    missing_lockfile::check(metadata, lockfile, binaries)
}

pub(super) fn check_suppression_missing_reason(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    suppression_missing_reason::check(
        metadata,
        &context.config.suppression,
        &context.project.source_index.suppressions,
    )
}

pub(super) fn check_unparsed_source(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .unparsed()
        .map(|(file, error)| unparsed_source::check(metadata, file.rust_source(), error))
        .collect()
}
