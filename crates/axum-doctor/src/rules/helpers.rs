use camino::Utf8Path;
use proc_macro2::Span;

use crate::model::{
    Diagnostic, DiagnosticBuilder, PackageInfo, ProjectSnapshot, SourceFile, SourceRange,
    SourceSpan,
};
use crate::rule::{
    built_in_metadata, RuleCheck, RuleContext, RuleDefinition, RuleExecutionMode, RuleMetadata,
    RuleMetadataSpec,
};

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

pub(super) fn selected_axum_packages(
    project: &ProjectSnapshot,
) -> impl Iterator<Item = &PackageInfo> {
    project
        .workspace
        .selected()
        .filter(|package| package.depends_on_axum)
}

pub(super) fn package<'a>(project: &'a ProjectSnapshot, name: &str) -> Option<&'a PackageInfo> {
    project
        .workspace
        .packages
        .iter()
        .find(|package| package.name == name)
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

pub(super) fn source_range(file: &SourceFile, span: Span) -> SourceRange {
    let start = span.start();
    let end = span.end();
    SourceRange::new(
        file.relative_path.clone(),
        start.line.max(1),
        start.column + 1,
        end.line.max(1),
        end.column + 1,
        None,
    )
}

pub(super) fn handler_body_diagnostics(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
    rule: web_doctor_core::rust_rules::HandlerRule,
    message: &str,
    help: &str,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for file in context.project.source_index.production_files() {
        let Some((source, syntax)) = file.parsed_source() else {
            continue;
        };
        let handlers = file
            .production_functions()
            .filter(|function| function.is_handler)
            .map(|function| function.range.clone())
            .collect::<Vec<_>>();
        if !handlers.is_empty() {
            diagnostics.extend(rule.check(metadata, source, syntax, &handlers, message, help));
        }
    }
    diagnostics
}

pub(super) fn path_matches_public(path: &str, public_path: &str) -> bool {
    if let Some(prefix) = public_path.strip_suffix('*') {
        path.starts_with(prefix)
    } else {
        path == public_path
    }
}
