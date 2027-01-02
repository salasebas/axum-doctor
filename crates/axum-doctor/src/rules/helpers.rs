use camino::Utf8Path;
use semver::Version;
use web_doctor_core::{Diagnostic, DiagnosticBuilder, RuleMetadataSpec, SourceSpan};
use web_doctor_engine::model::Project;

use crate::rule::{
    built_in_metadata, RuleCheck, RuleContext, RuleDefinition, RuleExecutionMode, RuleMetadata,
};

use super::AXUM;

pub(super) type RuleSpec = RuleMetadataSpec;
pub(super) type Location<'a> = (&'a Utf8Path, usize, usize);

pub(super) fn location(span: &SourceSpan) -> Location<'_> {
    (&span.file, span.line, span.column)
}

pub(super) fn workspace_rule(spec: RuleSpec, check: RuleCheck<'_>) -> RuleDefinition<'_> {
    rule(spec, RuleExecutionMode::Workspace, check)
}

pub(super) fn source_file_scan_rule(spec: RuleSpec, check: RuleCheck<'_>) -> RuleDefinition<'_> {
    rule(spec, RuleExecutionMode::SourceFileScan, check)
}

pub(super) fn route_index_rule(spec: RuleSpec, check: RuleCheck<'_>) -> RuleDefinition<'_> {
    rule(spec, RuleExecutionMode::RouteIndex, check)
}

pub(super) fn route_tree_rule(spec: RuleSpec, check: RuleCheck<'_>) -> RuleDefinition<'_> {
    rule(spec, RuleExecutionMode::RouteTree, check)
}

pub(super) fn handler_body_rule(spec: RuleSpec, check: RuleCheck<'_>) -> RuleDefinition<'_> {
    rule(spec, RuleExecutionMode::HandlerBody, check)
}

fn rule(
    spec: RuleSpec,
    execution_mode: RuleExecutionMode,
    check: RuleCheck<'_>,
) -> RuleDefinition<'_> {
    RuleDefinition::new(built_in_metadata(spec, execution_mode), check)
}

pub(super) fn base(metadata: &RuleMetadata) -> DiagnosticBuilder {
    metadata.diagnostic_builder()
}

pub(super) fn axum_version<'a>(project: &'a Project, package: &str) -> Option<&'a Version> {
    project.workspace.package(package)?.framework_version(AXUM)
}

pub(super) fn source_contains(context: &RuleContext<'_, '_>, package: &str, needle: &str) -> bool {
    context
        .project
        .source_index
        .contains_any(package, &[needle])
}

pub(super) fn one_per_location(diagnostics: impl Iterator<Item = Diagnostic>) -> Vec<Diagnostic> {
    let mut seen = Vec::new();
    diagnostics
        .filter(|diagnostic| {
            let is_new = !seen.contains(&diagnostic.span);
            if is_new {
                seen.push(diagnostic.span.clone());
            }
            is_new
        })
        .collect()
}

pub(super) fn path_matches_public(path: &str, public_path: &str) -> bool {
    if let Some(prefix) = public_path.strip_suffix('*') {
        path.starts_with(prefix)
    } else {
        path == public_path
    }
}
