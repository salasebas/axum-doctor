use crate::model::{
    Confidence, Diagnostic, DiagnosticBuilder, FunctionInfo, PackageInfo, ProjectSnapshot,
    RouteInfo, SourceFile, SourceRange,
};
use crate::rule::{
    RuleCheck, RuleContext, RuleDefinition, RuleExecutionMode, RuleMetadata, RuleMetadataSpec,
};

pub(super) type RuleSpec = RuleMetadataSpec;

pub(super) fn workspace_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::Workspace, check)
}

pub(super) fn workspace_file_scan_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::WorkspaceFileScan, check)
}

pub(super) fn dependency_graph_rule(spec: RuleSpec, check: RuleCheck) -> RuleDefinition {
    rule(spec, RuleExecutionMode::DependencyGraph, check)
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
    RuleDefinition::built_in(
        RuleMetadata::built_in(spec, execution_mode),
        execution_mode,
        check,
    )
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
    context
        .project
        .source_index
        .package_files(package)
        .any(|file| file.text.contains(needle))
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

pub(super) fn find_lines<'a>(
    context: &RuleContext<'a>,
    predicate: fn(&str) -> bool,
) -> Vec<(&'a SourceFile, usize, &'a str)> {
    let mut matches = Vec::new();
    for file in &context.project.source_index.files {
        for (index, line) in file.text.lines().enumerate() {
            if predicate(line) {
                matches.push((file, index + 1, line));
            }
        }
    }
    matches
}

pub(super) fn handler_body_diagnostics(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
    needles: &[&str],
    message: &'static str,
    help: &'static str,
    id: &'static str,
    slug: &'static str,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for file in &context.project.source_index.files {
        for function in file.functions.iter().filter(|function| function.is_handler) {
            if let Some(needle) = needles
                .iter()
                .find(|needle| function.body.contains(**needle))
            {
                diagnostics.push(
                    base(metadata)
                        .package(file.package.clone())
                        .span(file.span_at(function.start_line, 1))
                        .message(message)
                        .evidence("handler", format!("{} contains `{needle}`", function.name))
                        .help(help)
                        .fingerprint(format!(
                            "{id}:{}:{}:{}:{slug}",
                            file.package, file.relative_path, function.name
                        ))
                        .build(),
                );
            }
        }
    }
    diagnostics
}

pub(super) fn looks_like_secret_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let name_like = ["secret", "password", "api_key", "apikey", "token"]
        .iter()
        .any(|needle| lower.contains(needle));
    let value_like = line.contains('"')
        || line.contains("sk_live_")
        || line.contains("sk_test_")
        || line.contains("ghp_")
        || line.contains("gho_")
        || line.contains("AKIA");
    name_like && value_like && !lower.contains("example") && !lower.contains("placeholder")
}

pub(super) fn safe_secret_identifier(line: &str) -> Option<String> {
    let assignment_left = line.split_once('=').map_or(line, |(left, _)| left);
    assignment_left
        .split(|character: char| !is_rust_identifier_character(character))
        .rfind(|candidate| {
            !candidate.is_empty()
                && is_safe_identifier(candidate)
                && secret_name_candidate(candidate)
        })
        .map(ToString::to_string)
}

fn is_rust_identifier_character(character: char) -> bool {
    character == '_' || character.is_ascii_alphanumeric()
}

fn is_safe_identifier(candidate: &str) -> bool {
    candidate
        .chars()
        .next()
        .is_some_and(|character| character == '_' || character.is_ascii_alphabetic())
        && candidate.chars().all(is_rust_identifier_character)
}

fn secret_name_candidate(candidate: &str) -> bool {
    let lower = candidate.to_ascii_lowercase();
    ["secret", "password", "api_key", "apikey", "token"]
        .iter()
        .any(|needle| lower.contains(needle))
}

pub(super) fn first_pattern_range(file: &SourceFile, pattern: &str) -> SourceRange {
    for (index, line) in file.text.lines().enumerate() {
        if let Some(column) = line.find(pattern) {
            let start_column = column + 1;
            return SourceRange::new(
                file.relative_path.clone(),
                index + 1,
                start_column,
                index + 1,
                start_column + pattern.len(),
                Some(pattern.to_string()),
            );
        }
    }
    file.span_at(1, 1).point_range(Some(pattern.to_string()))
}

pub(super) fn handler_has_auth_marker(context: &RuleContext<'_>, route: &RouteInfo) -> bool {
    if route.handler_name.is_none() && route.handler_qualified_path.is_none() {
        return false;
    }
    context
        .project
        .source_index
        .package_files(&route.package)
        .flat_map(|file| &file.functions)
        .filter(|function| route_matches_function(route, function))
        .any(|function| {
            context
                .config
                .detect
                .auth_extractors
                .iter()
                .any(|marker| function.signature.contains(marker) || function.body.contains(marker))
        })
}

fn route_matches_function(route: &RouteInfo, function: &FunctionInfo) -> bool {
    if let Some(handler_qualified_path) = &route.handler_qualified_path {
        if route.confidence == Confidence::Low && !handler_qualified_path.contains("::") {
            return false;
        }
        return handler_qualified_path == &function_qualified_path(function);
    }

    route
        .handler_name
        .as_ref()
        .is_some_and(|handler_name| function.name == *handler_name)
}

fn function_qualified_path(function: &FunctionInfo) -> String {
    let mut path = function.module_path.clone();
    path.push(function.name.clone());
    path.join("::")
}

pub(super) fn path_matches_public(path: &str, public_path: &str) -> bool {
    if let Some(prefix) = public_path.strip_suffix('*') {
        path.starts_with(prefix)
    } else {
        path == public_path
    }
}
