use crate::model::{Diagnostic, SourceSpan};
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::{base, selected_axum_packages};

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
    if context.project.workspace.cargo_lock_exists {
        return Vec::new();
    }
    selected_axum_packages(context.project)
        .filter(|package| package.has_binary_target())
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("Application package has a binary target, but the workspace has no Cargo.lock.")
                .evidence("workspace", "Cargo.lock missing")
                .help("Commit Cargo.lock for deployable Rust applications so CI and production resolve the same dependency graph.")
                .fingerprint(format!("AXD0003:{}:missing-lockfile", package.name))
                .build()
        })
        .collect()
}

pub(super) fn check_workspace_resolver(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    if context.project.workspace.workspace_resolver.is_some() {
        return Vec::new();
    }
    vec![base(metadata)
        .message("Workspace manifest does not set an explicit resolver.")
        .evidence("Cargo.toml", "workspace.resolver missing")
        .help("Set `[workspace] resolver = \"2\"` to make feature resolution explicit.")
        .fingerprint("AXD0005:workspace:resolver-missing")
        .build()]
}

pub(super) fn check_suppression_missing_reason(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    if !context.config.suppression.require_reason {
        return Vec::new();
    }
    context
        .project
        .source_index
        .suppressions
        .iter()
        .filter(|suppression| suppression.reason.is_none())
        .map(|suppression| {
            base(metadata)
                .span(SourceSpan::new(
                    suppression.file.clone(),
                    suppression.start_line,
                    1,
                ))
                .message(format!(
                    "Suppression for {} is missing a reason.",
                    suppression.rule_id
                ))
                .evidence("suppression", format!("ignore {}", suppression.rule_id))
                .help("Add `reason=\"...\"` to explain why the suppression is intentional.")
                .fingerprint(format!(
                    "AXD0006:{}:{}",
                    suppression.file, suppression.start_line
                ))
                .build()
        })
        .collect()
}

pub(super) fn check_unused_suppression_metadata(
    _context: &RuleContext<'_>,
    _metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    Vec::new()
}
