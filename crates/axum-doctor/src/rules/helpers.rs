use std::collections::BTreeSet;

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
    let mut collector = CorsCredentialsCollector { file, first: None };
    collector.visit_file(parsed);
    collector.first.map(|call| credentials_range(file, call))
}

struct CorsCredentialsCollector<'a> {
    file: &'a SourceFile,
    first: Option<&'a ExprMethodCall>,
}

struct CorsPolicy<'a> {
    wildcard_origin: bool,
    credentials: Option<&'a ExprMethodCall>,
}

impl<'ast> Visit<'ast> for CorsCredentialsCollector<'ast> {
    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let Some(CorsPolicy {
            wildcard_origin: true,
            credentials: Some(credentials),
        }) = self.visit_chain(call)
        else {
            return;
        };
        if self
            .first
            .is_none_or(|first| credentials.method.span().start() < first.method.span().start())
        {
            self.first = Some(credentials);
        }
    }
}

impl<'ast> CorsCredentialsCollector<'ast> {
    fn visit_chain(&mut self, call: &'ast ExprMethodCall) -> Option<CorsPolicy<'ast>> {
        if self.file.test_code.contains(call.method.span()) {
            return None;
        }
        let policy = match ungrouped_expression(&call.receiver) {
            Expr::MethodCall(receiver) => self.visit_chain(receiver),
            Expr::Call(root) => {
                if self.file.test_code.contains(root.paren_token.span.open()) {
                    return None;
                }
                self.visit_expr_call(root);
                cors_constructor(root)
            }
            receiver => {
                self.visit_expr(receiver);
                None
            }
        };
        for arg in production_args(&call.args, &self.file.test_code) {
            self.visit_expr(arg);
        }
        let mut policy = policy?;
        let mut args = production_args(&call.args, &self.file.test_code);
        let arg = args.next().filter(|_| args.next().is_none());
        if call.method == "allow_origin" {
            policy.wildcard_origin = arg.is_some_and(is_any_expression);
        } else if call.method == "allow_credentials" {
            policy.credentials = arg.is_some_and(is_true).then_some(call);
        }
        Some(policy)
    }
}

fn cors_constructor(call: &ExprCall) -> Option<CorsPolicy<'_>> {
    let Expr::Path(path) = call.func.as_ref() else {
        return None;
    };
    let mut segments = path.path.segments.iter().rev();
    let method = &segments.next()?.ident;
    if segments.next()?.ident != "CorsLayer" {
        return None;
    }
    let wildcard_origin = match method.to_string().as_str() {
        "permissive" => true,
        "new" | "default" | "very_permissive" => false,
        _ => return None,
    };
    Some(CorsPolicy {
        wildcard_origin,
        credentials: None,
    })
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

pub(super) fn functions_with_auth_extractor<'a>(
    context: &RuleContext<'a>,
) -> BTreeSet<(&'a str, String)> {
    let markers = &context.config.detect.auth_extractors;
    let mut marked = BTreeSet::new();
    for file in context.project.source_index.production_files() {
        for function in file.production_functions() {
            let is_marked = markers
                .iter()
                .any(|marker| function.identifiers.contains(marker));
            if is_marked {
                marked.insert((file.package.as_str(), function_qualified_path(function)));
            }
        }
    }
    marked
}

pub(super) fn handler_has_auth_marker(
    marked: &BTreeSet<(&str, String)>,
    route: &RouteInfo,
) -> bool {
    route.handler_qualified_path.as_ref().is_some_and(|path| {
        let is_unresolved_name = route.confidence == Confidence::Low && !path.contains("::");
        !is_unresolved_name && marked.contains(&(route.package.as_str(), path.clone()))
    })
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
