use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{Expr, ExprCall, ExprMethodCall, Lit, Pat, Path};

use crate::config::DoctorConfig;
use crate::identifiers::production_identifiers;
use crate::model::{Confidence, HttpMethod, SourceFile, SourceSpan, UseImport};
use crate::source_index::production_args;

use super::model::{HandlerReference, MethodRouterCall, Scope};
use super::symbols::FunctionSymbolIndex;

pub(super) fn router_binding(pat: &Pat, value: &Expr) -> Option<String> {
    match pat {
        Pat::Ident(ident) => Some(ident.ident.to_string()),
        Pat::Type(typed) => router_binding(&typed.pat, value),
        Pat::Tuple(tuple) => {
            let Expr::MethodCall(call) = value else {
                return None;
            };
            if call.method != "split_for_parts" || !call.args.is_empty() {
                return None;
            }
            router_binding(tuple.elems.first()?, &call.receiver)
        }
        _ => None,
    }
}

pub(super) fn expr_path_ident(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Path(path) => {
            let segments = path_segments(&path.path)?;
            (segments.len() == 1).then(|| segments[0].clone())
        }
        Expr::Paren(paren) => expr_path_ident(&paren.expr),
        Expr::Group(group) => expr_path_ident(&group.expr),
        _ => None,
    }
}

pub(super) fn is_router_constructor(
    call: &ExprCall,
    file: &SourceFile,
    scope: &Scope,
    symbols: &FunctionSymbolIndex,
) -> bool {
    let Expr::Path(function) = call.func.as_ref() else {
        return false;
    };
    let mut segments = function
        .path
        .segments
        .iter()
        .rev()
        .map(|segment| &segment.ident);
    let (Some(method), Some(router)) = (segments.next(), segments.next()) else {
        return false;
    };
    let arity = production_args(&call.args, &file.test_code).count();
    if router == "OpenApiRouter" {
        return (arity == 0 && (method == "new" || method == "default"))
            || (arity == 1 && method == "with_openapi");
    }
    if arity != 0 || (method != "new" && method != "default") {
        return false;
    }
    if segments.next().is_some()
        || function.path.leading_colon.is_some()
        || function.qself.is_some()
    {
        return router == "Router";
    }
    scope.is_axum_router(&router.to_string(), file, symbols)
}

pub(super) fn registers_routes_macro(call: &ExprMethodCall, file: &SourceFile) -> bool {
    call.method == "routes"
        && matches!(production_args(&call.args, &file.test_code).next(), Some(Expr::Macro(expr))
            if expr.mac.path.segments.last().is_some_and(|segment| segment.ident == "routes"))
}

pub(crate) fn route_path_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(path) => Some(path.value()),
            _ => None,
        },
        Expr::Group(group) => route_path_literal(&group.expr),
        Expr::Paren(paren) => route_path_literal(&paren.expr),
        _ => None,
    }
}

pub(super) fn method_router_calls(
    expr: &Expr,
    scope: &Scope,
    config: &DoctorConfig,
    file: &SourceFile,
) -> Vec<MethodRouterCall> {
    match expr {
        Expr::Call(call) => method_router_function_call(call, scope, config, file)
            .into_iter()
            .collect(),
        Expr::MethodCall(method_call) => {
            let name = method_call.method.to_string();
            let method = http_method(&name);
            if method.is_none() && !preserves_method_router(&name) {
                return Vec::new();
            }
            let mut calls = method_router_calls(&method_call.receiver, scope, config, file);
            let argument = production_args(&method_call.args, &file.test_code).next();
            if let Some(method) = method {
                calls.push(method_router_call(method, argument, scope, config, file));
            } else if method_call.method == "layer" || method_call.method == "route_layer" {
                let markers = argument
                    .map(|expr| auth_markers(expr, config, file))
                    .unwrap_or_default();
                for call in &mut calls {
                    push_unique_strings(&mut call.auth_markers, &markers);
                }
            }
            calls
        }
        Expr::Group(group) => method_router_calls(&group.expr, scope, config, file),
        Expr::Paren(paren) => method_router_calls(&paren.expr, scope, config, file),
        _ => Vec::new(),
    }
}

fn preserves_method_router(name: &str) -> bool {
    let base = name.strip_suffix("_service").unwrap_or(name);
    http_method(base).is_some()
        || matches!(base, "connect" | "fallback" | "on")
        || matches!(
            name,
            "layer" | "route_layer" | "with_state" | "handle_error" | "merge" | "clone"
        )
}

fn method_router_function_call(
    call: &ExprCall,
    scope: &Scope,
    config: &DoctorConfig,
    file: &SourceFile,
) -> Option<MethodRouterCall> {
    let Expr::Path(function) = call.func.as_ref() else {
        return None;
    };
    let method = http_method(&function.path.segments.last()?.ident.to_string())?;
    Some(method_router_call(
        method,
        production_args(&call.args, &file.test_code).next(),
        scope,
        config,
        file,
    ))
}

fn method_router_call(
    method: HttpMethod,
    handler: Option<&Expr>,
    scope: &Scope,
    config: &DoctorConfig,
    file: &SourceFile,
) -> MethodRouterCall {
    MethodRouterCall {
        method,
        handler: handler.and_then(|expr| HandlerReference::from_expr(expr, scope)),
        auth_markers: handler
            .map(|expr| auth_markers(expr, config, file))
            .unwrap_or_default(),
    }
}

fn http_method(name: &str) -> Option<HttpMethod> {
    match name {
        "get" => Some(HttpMethod::Get),
        "post" => Some(HttpMethod::Post),
        "put" => Some(HttpMethod::Put),
        "patch" => Some(HttpMethod::Patch),
        "delete" => Some(HttpMethod::Delete),
        "head" => Some(HttpMethod::Head),
        "options" => Some(HttpMethod::Options),
        "trace" => Some(HttpMethod::Trace),
        "any" => Some(HttpMethod::Any),
        _ => None,
    }
}

pub(crate) fn path_segments(path: &Path) -> Option<Vec<String>> {
    let segments = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>();
    (!segments.is_empty()).then_some(segments)
}

pub(crate) const ABSOLUTE: &str = "";

pub(crate) fn rooted_segments(path: &Path) -> Vec<String> {
    let segments = path_segments(path).unwrap_or_default();
    rooted(path.leading_colon.is_some(), segments)
}

pub(crate) fn rooted_target(import: &UseImport) -> Vec<String> {
    rooted(import.is_absolute, import.target.clone())
}

fn rooted(is_absolute: bool, mut path: Vec<String>) -> Vec<String> {
    if is_absolute {
        path.insert(0, ABSOLUTE.to_owned());
    }
    path
}

pub(crate) fn candidate_paths(current_module: &[String], segments: &[String]) -> Vec<Vec<String>> {
    let Some(first) = segments.first() else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    match first.as_str() {
        "crate" => push_non_empty_path(&mut candidates, &segments[1..]),
        "self" => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(&segments[1..]);
            push_non_empty_path(&mut candidates, &path);
        }
        "super" => {
            let mut path = current_module.to_vec();
            let mut index = 0;
            while segments
                .get(index)
                .is_some_and(|segment| segment == "super")
            {
                path.pop();
                index += 1;
            }
            path.extend_from_slice(&segments[index..]);
            push_non_empty_path(&mut candidates, &path);
        }
        _ if segments.len() == 1 => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &path);
        }
        _ => {
            let mut local_path = current_module.to_vec();
            local_path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &local_path);
            push_non_empty_path(&mut candidates, segments);
        }
    }

    candidates.dedup();
    candidates
}

fn push_non_empty_path(paths: &mut Vec<Vec<String>>, path: &[String]) {
    if !path.is_empty() {
        paths.push(path.to_vec());
    }
}

pub(super) fn qualified_function_key(module_path: &[String], function_name: &str) -> String {
    let mut path = module_path.to_vec();
    path.push(function_name.to_string());
    qualified_path_key(&path)
}

fn qualified_path_key(path: &[String]) -> String {
    path.join("::")
}

pub(super) fn auth_markers(expr: &Expr, config: &DoctorConfig, file: &SourceFile) -> Vec<String> {
    let names = production_identifiers(expr, &file.test_code);
    config
        .detect
        .auth_extractors
        .iter()
        .chain(config.detect.auth_middleware.iter())
        .filter(|marker| names.contains(*marker))
        .cloned()
        .collect()
}

pub(super) fn method_span(file: &SourceFile, method_call: &ExprMethodCall) -> SourceSpan {
    let start = span_start(method_call.method.span());
    file.span_at(start.line, start.column + 1)
}

pub(super) fn router_id(file: &SourceFile, span: &SourceSpan) -> String {
    let mut id = format!(
        "{}:{}:{}:{}",
        file.package, file.scanned_path, span.line, span.column
    );
    if file.view != 0 {
        id.push_str(&format!(":{}", file.view));
    }
    id
}

pub(super) fn expr_reference(expr: &Expr, file: &SourceFile) -> String {
    match expr {
        Expr::Path(path) => path_segments(&path.path)
            .map(|segments| segments.join("::"))
            .unwrap_or_else(|| span_snippet(file, expr.span()).trim().to_string()),
        Expr::Call(call) => {
            let snippet = span_snippet(file, call.span()).trim().to_string();
            if snippet.is_empty() {
                "call expression".to_string()
            } else {
                snippet
            }
        }
        _ => {
            let snippet = span_snippet(file, expr.span()).trim().to_string();
            if snippet.is_empty() {
                "expression".to_string()
            } else {
                snippet
            }
        }
    }
}

pub(super) fn join_paths(prefix: &str, path: &str) -> String {
    if prefix.is_empty() {
        path.to_owned()
    } else if prefix.ends_with('/') {
        format!("{prefix}{}", path.trim_start_matches('/'))
    } else if path == "/" {
        prefix.to_owned()
    } else {
        format!("{prefix}{path}")
    }
}

pub(super) fn min_confidence(left: Confidence, right: Confidence) -> Confidence {
    if left <= right {
        left
    } else {
        right
    }
}

pub(super) fn push_unique_string(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

pub(super) fn push_unique_strings(values: &mut Vec<String>, additions: &[String]) {
    for value in additions {
        push_unique_string(values, value.clone());
    }
}

pub(super) fn span_start(span: Span) -> proc_macro2::LineColumn {
    span.start()
}

fn span_snippet(file: &SourceFile, span: Span) -> String {
    file.test_code.masked_source_text(span).unwrap_or_default()
}

/// Canonicalize an Axum route path for duplicate detection.
#[must_use]
pub fn canonicalize_route(path: &str) -> String {
    if path.is_empty() {
        return "/".to_owned();
    }

    path.split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                if segment.starts_with("{*") {
                    "{*}"
                } else {
                    "{}"
                }
            } else if segment.starts_with(':') {
                "{}"
            } else if segment.starts_with('*') {
                "{*}"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::{canonicalize_route, join_paths};

    #[test]
    fn canonicalizes_named_captures() {
        assert_eq!(canonicalize_route(""), "/");
        assert_eq!(canonicalize_route("//users//{id}//"), "//users//{}//");
        assert_eq!(canonicalize_route("/users/{id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/{user_id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/:id"), "/users/{}");
        assert_eq!(canonicalize_route("/files/{*path}"), "/files/{*}");
        assert_eq!(canonicalize_route("/files/*path"), "/files/{*}");
    }

    #[test]
    fn joins_nested_route_paths() {
        assert_eq!(join_paths("", "//users/"), "//users/");
        assert_eq!(join_paths("/api", "/users"), "/api/users");
        assert_eq!(join_paths("/api/", "/users/"), "/api/users/");
        assert_eq!(join_paths("/api", "//users"), "/api//users");
        assert_eq!(join_paths("/api//", "//users"), "/api//users");
        assert_eq!(join_paths("/", "/health"), "/health");
        assert_eq!(join_paths("/api", "/"), "/api");
        assert_eq!(join_paths("/api/", "/"), "/api/");
    }
}
