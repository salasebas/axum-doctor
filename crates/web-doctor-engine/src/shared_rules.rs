//! Rules that describe the workspace and run once for all frameworks.

use web_doctor_core::rust_rules::{
    dbg_macro, env_secret_fallback, missing_lockfile, suppression_missing_reason, unparsed_source,
    unused_suppression,
};
use web_doctor_core::{Category, Confidence, Diagnostic, RuleMetadataSpec, Severity, Suppression};

use crate::catalog::{RuleExecutionMode, RuleMetadata};
use crate::config::DoctorConfig;
use crate::framework::Framework;
use crate::model::{Project, SourceFile, WorkspaceInfo};

type RuleContext<'a> = web_doctor_core::RuleContext<'a, Project, DoctorConfig>;
type RuleCheck = web_doctor_core::RuleCheck<Project, DoctorConfig, RuleExecutionMode>;
type RuleDefinition = web_doctor_core::RuleDefinition<Project, DoctorConfig, RuleExecutionMode>;
pub(crate) type SharedRules =
    web_doctor_core::RuleRegistry<Project, DoctorConfig, RuleExecutionMode>;

pub(crate) const NO_APP: &str = "AXD0001";
pub(crate) const UNPARSED_SOURCE: &str = "AXD0008";

const DOCS_ROOT: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/crates/axum-doctor"
);

pub(crate) fn registry(no_app: RuleMetadata) -> SharedRules {
    let mut registry = SharedRules::new();
    registry.extend_catalog_only([no_app]);
    registry.extend([
        rule(
            missing_lockfile::spec("AXD0003"),
            RuleExecutionMode::Workspace,
            check_missing_lockfile,
        )
        .before_release(),
        rule(
            suppression_missing_reason::spec("AXD0006"),
            RuleExecutionMode::Workspace,
            check_suppression_missing_reason,
        ),
        rule(
            unparsed_source::spec(UNPARSED_SOURCE),
            RuleExecutionMode::SourceFileScan,
            check_unparsed_source,
        ),
    ]);
    registry.extend_catalog_only([unused_suppression_metadata()]);
    registry.extend([
        rule(
            dbg_macro::spec("AXD4004"),
            RuleExecutionMode::SourceFileScan,
            check_dbg_macro,
        )
        .before_release(),
        rule(
            env_secret_fallback::spec("AXD9002"),
            RuleExecutionMode::SourceFileScan,
            check_env_secret_fallback,
        )
        .opt_in(),
    ]);
    registry
}

fn rule(spec: RuleMetadataSpec, mode: RuleExecutionMode, check: RuleCheck) -> RuleDefinition {
    RuleDefinition::new(metadata(spec, mode), check)
}

const fn metadata(spec: RuleMetadataSpec, mode: RuleExecutionMode) -> RuleMetadata {
    RuleMetadata::built_in(spec, mode, DOCS_ROOT)
}

pub(crate) fn no_app_metadata(frameworks: &[&'static dyn Framework]) -> RuleMetadata {
    let names = alternatives(
        frameworks
            .iter()
            .map(|framework| framework.name().to_owned()),
    );
    let crates = crate_names(frameworks);
    metadata(
        RuleMetadataSpec {
            id: NO_APP,
            title: format!("No {names} app detected").leak(),
            category: Category::Project,
            severity: Severity::Info,
            confidence: Confidence::High,
            tags: &["project"],
            explanation: format!(
                "Reports workspaces where no member depends directly on {crates}."
            )
            .leak(),
            remediation: format!(
                "Check the workspace path and the app's {crates} dependency in `Cargo.toml`."
            )
            .leak(),
        },
        RuleExecutionMode::Workspace,
    )
}

pub(crate) fn no_app_diagnostic(
    metadata: &RuleMetadata,
    frameworks: &[&'static dyn Framework],
    workspace: &WorkspaceInfo,
) -> Option<Diagnostic> {
    let is_used = workspace
        .packages
        .iter()
        .any(|package| !package.frameworks.is_empty());
    let crates = crate_names(frameworks);
    (!is_used).then(|| {
        metadata
            .diagnostic_builder()
            .message(format!("No workspace member depends directly on {crates}."))
            .evidence(
                "cargo_metadata",
                format!("no direct {crates} dependency in workspace packages"),
            )
            .help(metadata.remediation)
            .build()
    })
}

fn crate_names(frameworks: &[&'static dyn Framework]) -> String {
    alternatives(
        frameworks
            .iter()
            .map(|framework| format!("`{}`", framework.dependency())),
    )
}

fn alternatives(names: impl Iterator<Item = String>) -> String {
    names.collect::<Vec<_>>().join(" or ")
}

fn check_missing_lockfile(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    let workspace = &context.project.workspace;
    let lockfile = if workspace.cargo_lock_exists {
        missing_lockfile::Lockfile::Present
    } else {
        missing_lockfile::Lockfile::Missing
    };
    let binaries = workspace
        .selected()
        .filter(|package| !package.frameworks.is_empty() && package.has_binary_target())
        .map(|package| package.name.as_str());
    missing_lockfile::check(metadata, lockfile, binaries)
}

fn check_suppression_missing_reason(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    suppression_missing_reason::check(
        metadata,
        &context.config.suppression,
        &context.project.source_index.suppressions,
    )
}

fn check_unparsed_source(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .unparsed()
        .map(|(file, error)| unparsed_source::check(metadata, file.rust_source(), error))
        .collect()
}

fn check_dbg_macro(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .production_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| dbg_macro::check(metadata, file, syntax))
        .collect()
}

fn check_env_secret_fallback(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .production_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| env_secret_fallback::check(metadata, file, syntax))
        .collect()
}

pub(crate) fn unused_suppression_diagnostic(suppression: &Suppression) -> Diagnostic {
    unused_suppression::check(&unused_suppression_metadata(), suppression)
}

fn unused_suppression_metadata() -> RuleMetadata {
    metadata(
        unused_suppression::spec("AXD0007"),
        RuleExecutionMode::DiagnosticPipeline,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_findings_made_outside_the_registry_lack_a_check() {
        let registry = registry(no_app_metadata(&[]));
        let without_check = registry
            .rules()
            .iter()
            .map(|rule| rule.id)
            .filter(|id| {
                let mut checks = registry.executable_rules().iter();
                !checks.any(|rule| rule.metadata.id == *id)
            })
            .collect::<Vec<_>>();
        assert_eq!(without_check, [NO_APP, "AXD0007"]);
    }
}
