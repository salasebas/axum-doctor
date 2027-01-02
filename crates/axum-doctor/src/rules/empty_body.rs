use std::collections::BTreeSet;

use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Block, Expr, ExprAsync, ExprCall, ExprClosure, ExprMethodCall, ExprReturn, ExprTuple,
    GenericArgument, Lit, PathArguments, ReturnType, Signature, Stmt, Type, TypeParamBound,
};
use web_doctor_core::rust_rules::{
    is_conditional, is_conditional_expr, is_conditional_statement, is_test_only,
};
use web_doctor_core::Diagnostic;
use web_doctor_engine::exits::may_leave;
use web_doctor_engine::model::SourceFile;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::base;
use super::AXUM;

pub(super) fn check_body_in_empty_response(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for package in context.project.workspace.selected_with(AXUM) {
        let files = context.project.source_index.production_files();
        for file in files.filter(|file| file.package == package.name) {
            let Some(syntax) = file.parsed() else {
                continue;
            };
            let handlers = context.project.handlers.in_file(file);
            let mut responses = Responses {
                handler_ends: handlers.map(|info| info.range.end).collect(),
                returns: Returns::default(),
                may_have_left: false,
                found: Vec::new(),
            };
            responses.visit_file(syntax);
            diagnostics.extend(
                responses
                    .found
                    .into_iter()
                    .map(|(at, status)| diagnostic(metadata, file, at, status)),
            );
        }
    }
    diagnostics
}

fn diagnostic(
    metadata: &RuleMetadata,
    file: &SourceFile,
    at: LineColumn,
    status: &str,
) -> Diagnostic {
    let span = file.span_at(at.line, at.column + 1);
    base(metadata)
        .package(file.package.clone())
        .message(format!(
            "A {status} response cannot have a body. The client gets its length in `Content-Length` but no content."
        ))
        .evidence("response", format!("status {status} with a non-empty body"))
        .help(metadata.remediation)
        .fingerprint(format!(
            "{}:{}:{}:{}:{}",
            metadata.id, file.package, span.file, span.line, span.column
        ))
        .span(span)
        .build()
}

/// Which values a function returns as a response.
#[derive(Debug, Clone, Copy, Default)]
struct Returns {
    plain: bool,
    ok: bool,
    err: bool,
}

impl Returns {
    const HANDLER: Self = Self {
        plain: true,
        ok: true,
        err: true,
    };

    fn of(signature: &Signature) -> Self {
        let ReturnType::Type(_, ty) = &signature.output else {
            return Self::default();
        };
        let (ok, err) = result_types(ty);
        Self {
            plain: is_response(ty),
            ok: ok.is_some_and(is_response),
            err: err.is_some_and(is_response),
        }
    }
}

struct Responses {
    handler_ends: BTreeSet<LineColumn>,
    returns: Returns,
    /// Whether some builds never reach the current code.
    may_have_left: bool,
    found: Vec<(LineColumn, &'static str)>,
}

impl Responses {
    fn function(&mut self, returns: Returns, block: &Block) {
        self.in_body(returns, |responses| {
            visit::visit_block(responses, block);
            if let Some(expr) = tail(block) {
                responses.returned(expr);
            }
        });
    }

    fn in_body(&mut self, returns: Returns, visit: impl FnOnce(&mut Self)) {
        let returns = std::mem::replace(&mut self.returns, returns);
        let may_have_left = std::mem::take(&mut self.may_have_left);
        visit(self);
        self.returns = returns;
        self.may_have_left = may_have_left;
    }

    fn returned(&mut self, expr: &Expr) {
        self.leaves(expr, &|responses, expr| match expr {
            Expr::Call(call) => {
                let wraps_response = match callee(call).as_deref() {
                    Some("Ok") => responses.returns.ok,
                    Some("Err") => responses.returns.err,
                    _ => false,
                };
                if let Some(value) = call.args.first().filter(|_| wraps_response) {
                    responses.response(value);
                }
            }
            _ if responses.returns.plain => responses.tuple(expr),
            _ => {}
        });
    }

    fn response(&mut self, expr: &Expr) {
        self.leaves(expr, &Self::tuple);
    }

    fn tuple(&mut self, expr: &Expr) {
        if self.may_have_left {
            return;
        }
        if let Expr::Tuple(tuple) = expr {
            self.found
                .extend(body_in_empty_response(tuple).map(|status| (tuple.span().start(), status)));
        }
    }

    /// Calls `check` with each expression that can become the value of `expr`.
    fn leaves(&mut self, expr: &Expr, check: &impl Fn(&mut Self, &Expr)) {
        if is_conditional_expr(expr) {
            return;
        }
        match ungrouped_expression(expr) {
            Expr::Block(expr) => {
                if let Some(expr) = tail(&expr.block) {
                    self.leaves(expr, check);
                }
            }
            Expr::If(expr) => {
                if let Some(expr) = tail(&expr.then_branch) {
                    self.leaves(expr, check);
                }
                if let Some((_, otherwise)) = &expr.else_branch {
                    self.leaves(otherwise, check);
                }
            }
            Expr::Match(expr) => {
                for arm in expr.arms.iter().filter(|arm| !is_conditional(&arm.attrs)) {
                    self.leaves(&arm.body, check);
                }
            }
            expr => check(self, expr),
        }
    }
}

impl<'ast> Visit<'ast> for Responses {
    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        if is_conditional_statement(statement) {
            self.may_have_left |= may_leave(|exits| exits.visit_stmt(statement));
        } else {
            visit::visit_stmt(self, statement);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if is_conditional_expr(expr) {
            self.may_have_left |= may_leave(|exits| exits.visit_expr(expr));
        } else {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if is_conditional(&arm.attrs) {
            self.may_have_left |= may_leave(|exits| exits.visit_arm(arm));
        } else {
            visit::visit_arm(self, arm);
        }
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Fn(item) => &item.attrs,
            syn::Item::Mod(item) => &item.attrs,
            syn::Item::Impl(item) => &item.attrs,
            _ => return,
        };
        if !is_test_only(attrs) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        let end = function.block.brace_token.span.close().end();
        let returns = if self.handler_ends.contains(&end) {
            Returns::HANDLER
        } else {
            Returns::of(&function.sig)
        };
        self.function(returns, &function.block);
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        if !is_test_only(&method.attrs) {
            self.function(Returns::of(&method.sig), &method.block);
        }
    }

    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        self.in_body(Returns::default(), |responses| {
            visit::visit_expr_closure(responses, closure);
        });
    }

    fn visit_expr_async(&mut self, block: &'ast ExprAsync) {
        self.in_body(Returns::default(), |responses| {
            visit::visit_expr_async(responses, block);
        });
    }

    fn visit_expr_return(&mut self, expr: &'ast ExprReturn) {
        if let Some(value) = &expr.expr {
            self.returned(value);
        }
        visit::visit_expr_return(self, expr);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "into_response" {
            self.response(&call.receiver);
        }
        visit::visit_expr_method_call(self, call);
    }
}

/// Returns the value of a block when every build compiles the same statements.
fn tail(block: &Block) -> Option<&Expr> {
    match block.stmts.last()? {
        Stmt::Expr(expr, None) if !block.stmts.iter().any(is_conditional_statement) => Some(expr),
        _ => None,
    }
}

fn is_response(ty: &Type) -> bool {
    let Type::ImplTrait(ty) = ty else {
        return false;
    };
    ty.bounds.iter().any(|bound| match bound {
        TypeParamBound::Trait(bound) => bound
            .path
            .segments
            .last()
            .is_some_and(|name| name.ident == "IntoResponse"),
        _ => false,
    })
}

fn result_types(ty: &Type) -> (Option<&Type>, Option<&Type>) {
    let Type::Path(ty) = ty else {
        return (None, None);
    };
    let Some(result) = ty
        .path
        .segments
        .last()
        .filter(|name| name.ident == "Result")
    else {
        return (None, None);
    };
    let PathArguments::AngleBracketed(args) = &result.arguments else {
        return (None, None);
    };
    let mut types = args.args.iter().filter_map(|arg| match arg {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    });
    (types.next(), types.next())
}

fn body_in_empty_response(tuple: &ExprTuple) -> Option<&'static str> {
    if tuple.elems.iter().any(is_conditional_expr) {
        return None;
    }
    let (status, body) = (tuple.elems.first()?, tuple.elems.last()?);
    let Expr::Path(status) = ungrouped_expression(status) else {
        return None;
    };
    let status = status.path.segments.last()?.ident.to_string();
    match status.as_str() {
        "NO_CONTENT" if is_text(body) || is_encoded(body) => Some("204"),
        "NOT_MODIFIED" if is_text(body) => Some("304"),
        _ => None,
    }
}

fn is_text(body: &Expr) -> bool {
    match ungrouped_expression(body) {
        Expr::Lit(literal) => matches!(&literal.lit, Lit::Str(text) if !text.value().is_empty()),
        Expr::MethodCall(call) => {
            let keeps_text = matches!(
                call.method.to_string().as_str(),
                "to_string" | "to_owned" | "into"
            );
            keeps_text && is_text(&call.receiver)
        }
        _ => false,
    }
}

fn is_encoded(body: &Expr) -> bool {
    match ungrouped_expression(body) {
        Expr::Call(call) => match (callee(call).as_deref(), call.args.first()) {
            (Some("Json"), Some(_)) => true,
            (Some("Html"), Some(text)) => is_text(text),
            _ => false,
        },
        _ => false,
    }
}

fn callee(call: &ExprCall) -> Option<String> {
    let Expr::Path(path) = ungrouped_expression(&call.func) else {
        return None;
    };
    let name = path.path.segments.last()?;
    Some(name.ident.to_string())
}
