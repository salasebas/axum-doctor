use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::{
    missing_lockfile, suppression_missing_reason, unparsed_source, workspace_resolver,
};

use super::helpers::{
    base, selected_axum_packages, source_file_scan_rule, workspace_rule, RuleSpec,
};

pub(crate) const UNPARSED_SOURCE: &str = "AXD0008";

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        workspace_rule(
            RuleSpec {
                id: "AXD0001",
                title: "No Axum app detected",
                category: Category::Project,
                severity: Severity::Info,
                confidence: Confidence::High,
                tags: &["project"],
                explanation: "Reports selected Rust workspaces where no package has a direct Axum dependency.",
                remediation: "Select the intended Axum package or add the direct axum dependency to the application package.",
            },
            check_no_axum,
        ),
        workspace_rule(
            RuleSpec {
                id: "AXD0002",
                title: "Multiple Axum apps detected",
                category: Category::Project,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["project", "workspace"],
                explanation: "Reports multi-package selections that contain more than one Axum application package.",
                remediation: "Run a focused package scan or keep workspace scanning only when multiple Axum apps are intentional.",
            },
            check_multiple_axum_apps,
        ).opt_in(),
        workspace_rule(
            missing_lockfile::spec("AXD0003"),
            check_missing_lockfile,
        ),
        workspace_rule(
            workspace_resolver::spec("AXD0005"),
            check_workspace_resolver,
        ),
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

pub(super) fn check_no_axum(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    if context.project.workspace.axum_packages().is_empty() {
        vec![base(metadata)
            .message("Found a Rust workspace, but no workspace package has a direct dependency on `axum`.")
            .evidence("cargo_metadata", "no direct `axum` dependency in workspace packages")
            .help("Add `axum` to the application package or pass `--package <name>` if the app package was not selected.")
            .fingerprint("AXD0001:workspace:no-axum")
            .build()]
    } else {
        Vec::new()
    }
}

pub(super) fn check_multiple_axum_apps(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let axum_packages = context.project.workspace.axum_packages();
    if axum_packages.len() > 1 && context.project.workspace.selected_packages.len() > 1 {
        vec![base(metadata)
            .message(format!(
                "Workspace contains multiple Axum packages: {}.",
                axum_packages
                    .iter()
                    .map(|package| package.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
            .evidence("cargo_metadata", "multiple selected packages depend on axum")
            .help("Use `--package <name>` for a focused run or keep `--workspace` when this is intentional.")
            .fingerprint("AXD0002:workspace:multiple-axum-apps")
            .build()]
    } else {
        Vec::new()
    }
}

pub(super) fn check_missing_lockfile(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let lockfile = if context.project.workspace.cargo_lock_exists {
        missing_lockfile::Lockfile::Present
    } else {
        missing_lockfile::Lockfile::Missing
    };
    let binaries = selected_axum_packages(context.project)
        .filter(|pkg| pkg.has_binary_target())
        .map(|pkg| pkg.name.as_str());
    missing_lockfile::check(metadata, lockfile, binaries)
}

pub(super) fn check_workspace_resolver(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    workspace_resolver::check(
        metadata,
        context.project.workspace.workspace_resolver.as_deref(),
    )
}

pub(super) fn check_suppression_missing_reason(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    suppression_missing_reason::check(
        metadata,
        &context.config.suppression,
        &context.project.source_index.suppressions,
    )
}

pub(super) fn check_unparsed_source(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .unparsed()
        .map(|(file, error)| unparsed_source::check(metadata, file.rust_source(), error))
        .collect()
}
