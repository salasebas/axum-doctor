use proc_macro2::Span;

use crate::model::{
    Diagnostic, DiagnosticBuilder, PackageInfo, ProjectSnapshot, SourceFile, SourceRange,
};
use crate::rule::{
    built_in_metadata, RuleCheck, RuleContext, RuleDefinition, RuleExecutionMode, RuleMetadata,
    RuleMetadataSpec,
};

pub(super) type RuleSpec = RuleMetadataSpec;

pub(super) fn workspace_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::Workspace, check)
}

pub(super) fn workspace_file_scan_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::WorkspaceFileScan, check)
}

pub(super) fn source_file_scan_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::SourceFileScan, check)
}

pub(super) fn route_index_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::RouteIndex, check)
}

pub(super) fn route_tree_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::RouteTree, check)
}

pub(super) fn handler_body_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::HandlerBody, check)
}

fn rule(spec: RuleSpec, execution_mode: RuleExecutionMode, check: RuleCheck) -> RuleDefinition {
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

pub(super) fn route_count(context: &RuleContext<'_>, package: &str) -> usize {
    context.project.route_index.package_routes(package).count()
}

pub(super) fn source_contains(context: &RuleContext<'_>, package: &str, needle: &str) -> bool {
    source_contains_any(context, package, &[needle])
}

pub(super) fn source_contains_any(
    context: &RuleContext<'_>,
    package: &str,
    needles: &[&str],
) -> bool {
    context.project.source_index.contains_any(package, needles)
}

pub(super) fn missing_package_pattern(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
    accepted: &[&str],
    message: &'static str,
    help: &'static str,
    id: &'static str,
    slug: &'static str,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter(|package| !source_contains_any(context, &package.name, accepted))
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message(message)
                .evidence(
                    "source_index",
                    format!("missing patterns: {}", accepted.join(", ")),
                )
                .help(help)
                .fingerprint(format!("{id}:{}:{slug}", package.name))
                .build()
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
    context: &RuleContext<'_>,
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
