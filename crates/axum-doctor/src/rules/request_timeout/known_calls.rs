use proc_macro2::{TokenStream, TokenTree};
use syn::{Expr, Member, Path};

use crate::route_index::path_segments;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KnownCall {
    Router,
    Serve,
    Drop,
    Wrapper,
    MiddlewareFn,
    OptionalLayer,
    TimeoutLayer,
    TimeoutService,
    ServiceBuilder,
    EmptyMethodRouter,
    MethodRouter,
    Constructor,
}

pub(super) fn known_call(path: &[String]) -> Option<KnownCall> {
    let (name, owner) = match path {
        [.., owner, name] => (name.as_str(), owner.as_str()),
        [name] => (name.as_str(), ""),
        [] => return None,
    };
    match (owner, name) {
        ("Router" | "OpenApiRouter", "new" | "default" | "with_openapi") => {
            return Some(KnownCall::Router)
        }
        ("", "Ok" | "Some") => return Some(KnownCall::Wrapper),
        ("" | "axum", "serve") => return Some(KnownCall::Serve),
        ("" | "mem", "drop") => return Some(KnownCall::Drop),
        ("ServiceBuilder", "new" | "default") => return Some(KnownCall::ServiceBuilder),
        ("MethodRouter", "new" | "default") => return Some(KnownCall::EmptyMethodRouter),
        _ => {}
    }
    match name {
        "from_fn" | "from_fn_with_state" | "from_fn_with_state_arc" => {
            return Some(KnownCall::MiddlewareFn)
        }
        "option_layer" => return Some(KnownCall::OptionalLayer),
        _ if registers_method(name) => return Some(KnownCall::MethodRouter),
        _ => {}
    }
    let type_name = if is_type_name(name) { name } else { owner };
    if !is_type_name(type_name) {
        return None;
    }
    if !type_name.to_ascii_lowercase().contains("timeout") || bounds_body_only(type_name) {
        return Some(KnownCall::Constructor);
    }
    match type_name {
        "TimeoutLayer" if is_tower_type(path, type_name) => Some(KnownCall::TimeoutLayer),
        "Timeout" if is_tower_type(path, type_name) => Some(KnownCall::TimeoutService),
        _ => None,
    }
}

pub(super) fn registers_method(name: &str) -> bool {
    let verb = name.strip_suffix("_service").unwrap_or(name);
    matches!(
        verb,
        "get"
            | "post"
            | "put"
            | "patch"
            | "delete"
            | "head"
            | "options"
            | "trace"
            | "connect"
            | "any"
            | "on"
    )
}

fn is_type_name(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_uppercase())
}

fn bounds_body_only(type_name: &str) -> bool {
    matches!(
        type_name,
        "RequestBodyTimeoutLayer"
            | "ResponseBodyTimeoutLayer"
            | "RequestBodyTimeout"
            | "ResponseBodyTimeout"
    )
}

fn is_tower_type(path: &[String], type_name: &str) -> bool {
    path.first()
        .is_some_and(|root| root == type_name || root == "tower" || root == "tower_http")
}

pub(super) fn keeps_receiver(method: &str) -> bool {
    matches!(
        method,
        "clone"
            | "as_ref"
            | "into"
            | "ok"
            | "unwrap"
            | "expect"
            | "map_err"
            | "context"
            | "with_context"
            | "wrap_err"
            | "wrap_err_with"
            | "with_state"
            | "fallback"
            | "fallback_service"
            | "method_not_allowed_fallback"
            | "reset_fallback"
            | "without_v07_checks"
            | "into_service"
            | "as_service"
            | "into_make_service"
            | "into_make_service_with_connect_info"
    )
}

pub(super) fn describe(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Path(path) => Some(segments(&path.path).join("::")),
        Expr::Call(call) => Some(format!("{}(..)", describe(&call.func)?)),
        Expr::MethodCall(call) => describe(&call.receiver),
        Expr::Field(field) => match &field.member {
            Member::Named(name) => Some(name.to_string()),
            Member::Unnamed(_) => None,
        },
        Expr::Reference(expr) => describe(&expr.expr),
        Expr::Try(expr) => describe(&expr.expr),
        Expr::Await(expr) => describe(&expr.base),
        _ => None,
    }
}

pub(super) fn segments(path: &Path) -> Vec<String> {
    path_segments(path).unwrap_or_default()
}

pub(super) fn last_segment(path: &Path) -> String {
    path.segments
        .last()
        .map(|segment| segment.ident.to_string())
        .unwrap_or_default()
}

pub(super) fn identifiers(tokens: TokenStream) -> Vec<String> {
    let mut names = Vec::new();
    for token in tokens {
        match token {
            TokenTree::Ident(ident) => names.push(ident.to_string()),
            TokenTree::Group(group) => names.extend(identifiers(group.stream())),
            _ => {}
        }
    }
    names
}
