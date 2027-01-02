use proc_macro2::Span;
use syn::{Expr, ExprMethodCall, Pat};

use crate::route_index::path_segments;
use crate::source_index::ungrouped_expression;

const VERBS: [&str; 6] = ["get", "post", "put", "patch", "delete", "head"];

#[derive(Clone, Copy)]
pub(super) struct Sent {
    pub(super) span: Span,
    pub(super) unwrapped: bool,
}

#[derive(Clone, Default)]
pub(super) struct Bindings(Vec<(String, Binding)>);

#[derive(Clone, Copy)]
enum Binding {
    Request,
    Result(Span),
    Other,
}

impl Bindings {
    pub(super) fn bind(&mut self, pat: &Pat, value: Option<&Expr>) {
        let Some(name) = bound_name(pat) else {
            return;
        };
        let binding = match value {
            Some(value) if self.is_request(value) => Binding::Request,
            Some(value) => match self.sent(value) {
                Some(Sent {
                    span,
                    unwrapped: false,
                }) => Binding::Result(span),
                _ => Binding::Other,
            },
            None => Binding::Other,
        };
        self.0.push((name.to_string(), binding));
    }

    pub(super) fn depth(&self) -> usize {
        self.0.len()
    }

    pub(super) fn truncate(&mut self, depth: usize) {
        self.0.truncate(depth);
    }

    fn get(&self, expr: &Expr) -> Option<Binding> {
        let Expr::Path(path) = expr else { return None };
        let name = path.path.get_ident()?;
        self.0
            .iter()
            .rev()
            .find(|(bound, _)| name == bound)
            .map(|(_, binding)| *binding)
    }

    pub(super) fn sent(&self, expr: &Expr) -> Option<Sent> {
        let expr = ungrouped_expression(expr);
        match expr {
            Expr::Try(node) => Some(Sent {
                unwrapped: true,
                ..self.sent(&node.expr)?
            }),
            Expr::Await(node) => self.pending(&node.base),
            Expr::MethodCall(call) => match call.method.to_string().as_str() {
                "unwrap" | "expect" => Some(Sent {
                    unwrapped: true,
                    ..self.sent(&call.receiver)?
                }),
                "map_err" | "context" | "with_context" | "wrap_err" | "wrap_err_with"
                | "inspect_err" | "ok" => self.sent(&call.receiver),
                _ => self.request_sent(call),
            },
            _ => match self.get(expr)? {
                Binding::Result(span) => Some(Sent {
                    span,
                    unwrapped: false,
                }),
                Binding::Request | Binding::Other => None,
            },
        }
    }

    fn pending(&self, expr: &Expr) -> Option<Sent> {
        match ungrouped_expression(expr) {
            Expr::MethodCall(call) => self.request_sent(call),
            Expr::Call(call) => {
                let Expr::Path(function) = call.func.as_ref() else {
                    return None;
                };
                let path = path_segments(&function.path)?;
                match path.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                    ["reqwest", "get"] => Some(Sent {
                        span: function.path.segments.last()?.ident.span(),
                        unwrapped: false,
                    }),
                    [.., "timeout" | "timeout_at"] => self.pending(call.args.iter().nth(1)?),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn request_sent(&self, call: &ExprMethodCall) -> Option<Sent> {
        (call.method == "send" && call.args.is_empty() && self.is_request(&call.receiver)).then(
            || Sent {
                span: call.method.span(),
                unwrapped: false,
            },
        )
    }

    fn is_request(&self, expr: &Expr) -> bool {
        match ungrouped_expression(expr) {
            Expr::MethodCall(call) => {
                let verb = match call.args.len() {
                    1 => VERBS.iter().any(|verb| call.method == verb),
                    2 => call.method == "request",
                    _ => false,
                };
                verb || call.method != "send" && self.is_request(&call.receiver)
            }
            expr @ Expr::Path(_) => matches!(self.get(expr), Some(Binding::Request)),
            _ => false,
        }
    }
}

pub(super) fn bound_name(pat: &Pat) -> Option<&syn::Ident> {
    match pat {
        Pat::Ident(pat) if pat.subpat.is_none() => Some(&pat.ident),
        Pat::Type(pat) => bound_name(&pat.pat),
        Pat::Paren(pat) => bound_name(&pat.pat),
        _ => None,
    }
}
