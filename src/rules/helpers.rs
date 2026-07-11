use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprAssign, ExprCall, ExprMethodCall, ExprStruct, Lit, Member, Pat};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SecretAssignment {
    pub(super) line: usize,
    pub(super) identifier: String,
}

pub(super) fn hardcoded_secret_assignments(file: &SourceFile) -> Vec<SecretAssignment> {
    let Ok(parsed) = syn::parse_file(&file.text) else {
        return Vec::new();
    };

    let mut collector = SecretAssignmentCollector::default();
    collector.visit_file(&parsed);
    collector.assignments
}

#[derive(Default)]
struct SecretAssignmentCollector {
    assignments: Vec<SecretAssignment>,
}

impl SecretAssignmentCollector {
    fn collect(&mut self, identifier: &syn::Ident, value: &Expr) {
        let identifier = identifier.to_string();
        let Some(literal) = direct_string_literal(value) else {
            return;
        };
        if !secret_name_candidate(&identifier)
            || is_placeholder_secret_example(&identifier, literal)
        {
            return;
        }

        self.assignments.push(SecretAssignment {
            line: value.span().start().line.max(1),
            identifier,
        });
    }

    fn collect_member(&mut self, member: &Member, value: &Expr) {
        if let Member::Named(identifier) = member {
            self.collect(identifier, value);
        }
    }
}

impl<'ast> Visit<'ast> for SecretAssignmentCollector {
    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.collect(&item.ident, &item.expr);
        syn::visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.collect(&item.ident, &item.expr);
        syn::visit::visit_item_static(self, item);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let (Pat::Ident(identifier), Some(init)) = (&local.pat, &local.init) {
            self.collect(&identifier.ident, &init.expr);
        }
        syn::visit::visit_local(self, local);
    }

    fn visit_expr_struct(&mut self, expression: &'ast ExprStruct) {
        for field in &expression.fields {
            self.collect_member(&field.member, &field.expr);
        }
        syn::visit::visit_expr_struct(self, expression);
    }

    fn visit_expr_assign(&mut self, assign: &'ast ExprAssign) {
        match ungrouped_expression(&assign.left) {
            Expr::Field(field) => self.collect_member(&field.member, &assign.right),
            Expr::Path(path) => {
                if let Some(identifier) = path.path.get_ident() {
                    self.collect(identifier, &assign.right);
                }
            }
            _ => {}
        }
        syn::visit::visit_expr_assign(self, assign);
    }
}

fn direct_string_literal(expression: &Expr) -> Option<&syn::LitStr> {
    match expression {
        Expr::Group(group) => direct_string_literal(&group.expr),
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(value) => Some(value),
            _ => None,
        },
        Expr::Paren(paren) => direct_string_literal(&paren.expr),
        _ => None,
    }
}

fn is_placeholder_secret_example(identifier: &str, literal: &syn::LitStr) -> bool {
    [identifier, &literal.value()].iter().any(|value| {
        let lower = value.to_ascii_lowercase();
        lower.contains("example") || lower.contains("placeholder")
    })
}

fn secret_name_candidate(candidate: &str) -> bool {
    let segments = candidate
        .split('_')
        .filter(|segment| !segment.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();

    segments
        .iter()
        .any(|segment| matches!(segment.as_str(), "secret" | "password" | "apikey" | "token"))
        || segments
            .windows(2)
            .any(|segments| segments[0] == "api" && segments[1] == "key")
}

pub(super) fn active_cors_credentials_wildcard(file: &SourceFile) -> Option<SourceRange> {
    let parsed = syn::parse_file(&file.text).ok()?;
    let mut collector = CorsCredentialsCollector {
        file,
        credentials_range: None,
        wildcard_origin: false,
    };
    collector.visit_file(&parsed);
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
        if is_cors_permissive_call(call) {
            self.wildcard_origin = true;
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "allow_origin" && call.args.iter().any(is_any_expression) {
            self.wildcard_origin = true;
        }
        if call.method == "allow_credentials"
            && is_allow_credentials_true(call)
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

fn is_allow_credentials_true(call: &ExprMethodCall) -> bool {
    call.args.len() == 1
        && call
            .args
            .first()
            .is_some_and(|argument| matches!(ungrouped_expression(argument), Expr::Lit(literal) if matches!(&literal.lit, Lit::Bool(value) if value.value)))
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

#[cfg(test)]
mod tests {
    use super::secret_name_candidate;

    #[test]
    fn recognizes_secret_identifier_segments() {
        for identifier in [
            "JWT_SECRET",
            "API_KEY",
            "APIKEY",
            "PASSWORD",
            "ACCESS_TOKEN",
            "REFRESH_TOKEN",
            "TOKEN",
        ] {
            assert!(secret_name_candidate(identifier), "{identifier}");
        }
    }

    #[test]
    fn ignores_plural_token_namespace_segments() {
        assert!(!secret_name_candidate("JWT_REDIS_REVOKED_TOKENS_KEY"));
    }
}
