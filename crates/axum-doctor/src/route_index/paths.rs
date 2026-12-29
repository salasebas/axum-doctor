use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{Expr, ExprCall, ExprMethodCall, Lit, Pat, Path};

use crate::config::DoctorConfig;
use crate::model::{Confidence, HttpMethod, SourceFile, SourceSpan, UseImport};

use super::model::{HandlerReference, MethodRouterCall, Scope};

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

pub(super) fn is_router_constructor(call: &ExprCall) -> bool {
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
    if router == "OpenApiRouter" {
        return (call.args.is_empty() && (method == "new" || method == "default"))
            || (call.args.len() == 1 && method == "with_openapi");
    }
    router == "Router" && method == "new" && call.args.is_empty()
}

pub(super) fn registers_routes_macro(call: &ExprMethodCall) -> bool {
    call.method == "routes"
        && matches!(call.args.first(), Some(Expr::Macro(expr))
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
) -> Vec<MethodRouterCall> {
    match expr {
        Expr::Call(call) => method_router_function_call(call, scope, config)
            .into_iter()
            .collect(),
        Expr::MethodCall(method_call) => {
            let mut calls = method_router_calls(&method_call.receiver, scope, config);
            let argument = method_call.args.first();
            if let Some(method) = http_method_ident(&method_call.method) {
                calls.push(method_router_call(method, argument, scope, config));
            } else if method_call.method == "layer" || method_call.method == "route_layer" {
                let markers = argument
                    .map(|expr| auth_markers(expr, config))
                    .unwrap_or_default();
                for call in &mut calls {
                    push_unique_strings(&mut call.auth_markers, &markers);
                }
            }
            calls
        }
        Expr::Group(group) => method_router_calls(&group.expr, scope, config),
        Expr::Paren(paren) => method_router_calls(&paren.expr, scope, config),
        _ => Vec::new(),
    }
}

fn method_router_function_call(
    call: &ExprCall,
    scope: &Scope,
    config: &DoctorConfig,
) -> Option<MethodRouterCall> {
    let Expr::Path(function) = call.func.as_ref() else {
        return None;
    };
    let method = http_method_ident(&function.path.segments.last()?.ident)?;
    Some(method_router_call(method, call.args.first(), scope, config))
}

fn method_router_call(
    method: HttpMethod,
    handler: Option<&Expr>,
    scope: &Scope,
    config: &DoctorConfig,
) -> MethodRouterCall {
    MethodRouterCall {
        method,
        handler: handler.and_then(|expr| HandlerReference::from_expr(expr, scope)),
        auth_markers: handler
            .map(|expr| auth_markers(expr, config))
            .unwrap_or_default(),
    }
}

fn http_method_ident(ident: &proc_macro2::Ident) -> Option<HttpMethod> {
    if ident == "get" {
        Some(HttpMethod::Get)
    } else if ident == "post" {
        Some(HttpMethod::Post)
    } else if ident == "put" {
        Some(HttpMethod::Put)
    } else if ident == "patch" {
        Some(HttpMethod::Patch)
    } else if ident == "delete" {
        Some(HttpMethod::Delete)
    } else if ident == "head" {
        Some(HttpMethod::Head)
    } else if ident == "options" {
        Some(HttpMethod::Options)
    } else if ident == "trace" {
        Some(HttpMethod::Trace)
    } else if ident == "any" {
        Some(HttpMethod::Any)
    } else {
        None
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

pub(super) fn auth_markers(expr: &Expr, config: &DoctorConfig) -> Vec<String> {
    let source = span_snippet(expr.span());
    config
        .detect
        .auth_extractors
        .iter()
        .chain(config.detect.auth_middleware.iter())
        .filter(|marker| source.contains(marker.as_str()))
        .cloned()
        .collect()
}

pub(super) fn method_span(file: &SourceFile, method_call: &ExprMethodCall) -> SourceSpan {
    let start = span_start(method_call.method.span());
    file.span_at(start.line, start.column + 1)
}

pub(super) fn router_id(file: &SourceFile, span: &SourceSpan) -> String {
    format!(
        "{}:{}:{}:{}",
        file.package, file.scanned_path, span.line, span.column
    )
}

pub(super) fn expr_reference(expr: &Expr) -> String {
    match expr {
        Expr::Path(path) => path_segments(&path.path)
            .map(|segments| segments.join("::"))
            .unwrap_or_else(|| span_snippet(expr.span()).trim().to_string()),
        Expr::Call(call) => {
            let snippet = span_snippet(call.span()).trim().to_string();
            if snippet.is_empty() {
                "call expression".to_string()
            } else {
                snippet
            }
        }
        _ => {
            let snippet = span_snippet(expr.span()).trim().to_string();
            if snippet.is_empty() {
                "expression".to_string()
            } else {
                snippet
            }
        }
    }
}

pub(super) fn join_paths(prefix: &str, path: &str) -> String {
    let normalized_prefix = normalize_path(prefix);
    let normalized_path = normalize_path(path);
    if normalized_prefix == "/" {
        return normalized_path;
    }
    if normalized_path == "/" {
        return normalized_prefix;
    }
    format!(
        "{}/{}",
        normalized_prefix.trim_end_matches('/'),
        normalized_path.trim_start_matches('/')
    )
}

fn normalize_path(path: &str) -> String {
    if path.is_empty() {
        return "/".to_string();
    }
    let mut normalized = path.to_string();
    if !normalized.starts_with('/') {
        normalized.insert(0, '/');
    }
    while normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    normalized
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

fn span_snippet(span: Span) -> String {
    span.source_text().unwrap_or_default()
}

/// Canonicalize an Axum route path for duplicate detection.
#[must_use]
pub fn canonicalize_route(path: &str) -> String {
    let mut normalized = String::new();
    let mut previous_slash = false;
    for character in path.chars() {
        if character == '/' {
            if !previous_slash {
                normalized.push(character);
            }
            previous_slash = true;
        } else {
            normalized.push(character);
            previous_slash = false;
        }
    }

    if normalized.is_empty() {
        normalized.push('/');
    }

    normalized
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                if segment.starts_with("{*") {
                    "{*}".to_string()
                } else {
                    "{}".to_string()
                }
            } else if segment.starts_with(':') {
                "{}".to_string()
            } else if segment.starts_with('*') {
                "{*}".to_string()
            } else {
                segment.to_string()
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
