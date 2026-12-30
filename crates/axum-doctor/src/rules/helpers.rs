use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, Lit};

use crate::model::{
    Confidence, Diagnostic, DiagnosticBuilder, FunctionInfo, PackageInfo, ProjectSnapshot,
    RouteInfo, SourceFile, SourceRange,
};
use crate::rule::{
    built_in_metadata, RuleCheck, RuleContext, RuleDefinition, RuleExecutionMode, RuleMetadata,
    RuleMetadataSpec,
};
use crate::source_index::production_args;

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

pub(super) fn find_lines<'a>(
    context: &RuleContext<'a>,
    predicate: fn(&str) -> bool,
) -> Vec<(&'a SourceFile, usize, &'a str)> {
    let mut matches = Vec::new();
    for file in context.project.source_index.production_files() {
        for (index, line) in file.production_text().lines().enumerate() {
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

pub(super) fn active_cors_credentials_wildcard(file: &SourceFile) -> Option<SourceRange> {
    let parsed = file.parsed()?;
    let mut collector = CorsCredentialsCollector {
        file,
        credentials_range: None,
        wildcard_origin: false,
    };
    collector.visit_file(parsed);
    collector
        .wildcard_origin
        .then_some(collector.credentials_range)
        .flatten()
}

struct CorsCredentialsCollector<'a> {
    file: &'a SourceFile,
    credentials_range: Option<SourceRange>,
    wildcard_origin: bool,
}

impl<'ast> Visit<'ast> for CorsCredentialsCollector<'_> {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if self.file.test_code.contains(call.paren_token.span.open()) {
            return;
        }
        if is_cors_permissive_call(call) {
            self.wildcard_origin = true;
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if self.file.test_code.contains(call.method.span()) {
            return;
        }
        let mut args = production_args(&call.args, &self.file.test_code);
        if call.method == "allow_origin" && args.any(is_any_expression) {
            self.wildcard_origin = true;
        }
        if call.method == "allow_credentials"
            && args.next().is_some_and(is_true)
            && args.next().is_none()
            && self.credentials_range.is_none()
        {
            self.credentials_range = Some(credentials_range(self.file, call));
        }
        syn::visit::visit_expr_method_call(self, call);
    }
}

fn is_cors_permissive_call(call: &ExprCall) -> bool {
    let Expr::Path(path) = call.func.as_ref() else {
        return false;
    };
    let mut segments = path.path.segments.iter().rev();
    matches!(
        (segments.next(), segments.next()),
        (Some(method), Some(type_name))
            if method.ident == "permissive" && type_name.ident == "CorsLayer"
    )
}

fn is_any_expression(expression: &Expr) -> bool {
    let Expr::Path(path) = expression else {
        return false;
    };
    path.path
        .segments
        .last()
        .is_some_and(|segment| segment.ident == "Any")
}

fn is_true(argument: &Expr) -> bool {
    matches!(ungrouped_expression(argument), Expr::Lit(literal) if matches!(&literal.lit, Lit::Bool(value) if value.value))
}

fn ungrouped_expression(expression: &Expr) -> &Expr {
    match expression {
        Expr::Group(group) => ungrouped_expression(&group.expr),
        Expr::Paren(paren) => ungrouped_expression(&paren.expr),
        _ => expression,
    }
}

fn credentials_range(file: &SourceFile, call: &ExprMethodCall) -> SourceRange {
    let start = call.method.span().start();
    let end = call.paren_token.span.close().end();
    SourceRange::new(
        file.relative_path.clone(),
        start.line.max(1),
        start.column + 1,
        end.line.max(1),
        end.column + 1,
        Some("allow_credentials(true)".to_string()),
    )
}

pub(super) fn handler_has_auth_marker(context: &RuleContext<'_>, route: &RouteInfo) -> bool {
    if route.handler_name.is_none() && route.handler_qualified_path.is_none() {
        return false;
    }
    context
        .project
        .source_index
        .production_files()
        .filter(|file| file.package == route.package)
        .flat_map(SourceFile::production_functions)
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
