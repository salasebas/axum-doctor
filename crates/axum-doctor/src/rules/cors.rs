use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprMethodCall, Lit};
use web_doctor_core::rust_rules::{is_test_only_expr, visit_macro_arguments, TestCode};

use crate::model::SourceFile;
use crate::source_index::{call_span, production_args, ungrouped_expression, LocalValues};

pub(super) fn cors_policies(file: &SourceFile) -> Vec<CorsPolicy> {
    let Some(parsed) = file.parsed() else {
        return Vec::new();
    };
    if !file.text.contains("CorsLayer") {
        return Vec::new();
    }
    let mut collector = CorsPolicies {
        tests: &file.test_code,
        policies: Vec::new(),
        bindings: LocalValues::default(),
    };
    collector.visit_file(parsed);
    collector.policies
}

struct CorsPolicies<'a> {
    tests: &'a TestCode,
    policies: Vec<CorsPolicy>,
    bindings: LocalValues,
}

#[derive(Clone, Copy)]
pub(super) struct CorsPolicy {
    pub(super) expression: Span,
    pub(super) constructor: &'static str,
    wildcard_origin: bool,
    wildcard_methods: bool,
    wildcard_headers: bool,
    credentials: Option<Span>,
    configured: bool,
}

impl CorsPolicy {
    pub(super) fn is_permissive(&self) -> bool {
        self.configured && (self.wildcard_origin || self.wildcard_methods || self.wildcard_headers)
    }

    pub(super) fn wildcard_credentials(&self) -> Option<Span> {
        self.credentials
            .filter(|_| self.configured && self.wildcard_origin)
    }
}

impl<'ast> Visit<'ast> for CorsPolicies<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.inspect(expr);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let outer = std::mem::take(&mut self.bindings);
        visit::visit_block(self, block);
        self.bindings = outer;
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if self.tests.contains(local.span()) {
            return;
        }
        let policy = local
            .init
            .as_ref()
            .and_then(|init| self.inspect(&init.expr));
        if let Some((_, otherwise)) = local.init.as_ref().and_then(|init| init.diverge.as_ref()) {
            self.visit_expr(otherwise);
        }
        self.bindings
            .bind(&local.pat, policy.map(|(index, _)| index));
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        let policy = self.inspect(&assign.right);
        if !self
            .bindings
            .assign(&assign.left, policy.map(|(index, _)| index))
        {
            self.visit_expr(&assign.left);
        }
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if !self.tests.contains(invocation.path.span()) {
            visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
        }
    }
}

impl CorsPolicies<'_> {
    fn inspect(&mut self, expr: &Expr) -> Option<(usize, Option<Span>)> {
        if self.tests.contains(expr.span()) || is_test_only_expr(expr) {
            return None;
        }
        match ungrouped_expression(expr) {
            Expr::Call(call) => {
                let policy = self.visit_constructor(call)?;
                let span = policy.expression;
                let index = self.policies.len();
                self.policies.push(policy);
                Some((
                    index,
                    Some(match expr {
                        Expr::Call(_) => span,
                        _ => expr.span(),
                    }),
                ))
            }
            Expr::MethodCall(call) => {
                let (index, span) = self.visit_chain(call)?;
                Some((
                    index,
                    span.map(|span| match expr {
                        Expr::MethodCall(_) => span,
                        _ => expr.span(),
                    }),
                ))
            }
            Expr::Path(_) => self.bindings.get(expr).map(|index| (index, None)),
            expr => {
                visit::visit_expr(self, expr);
                None
            }
        }
    }

    fn visit_constructor(&mut self, call: &ExprCall) -> Option<CorsPolicy> {
        if self.tests.contains(call.paren_token.span.open()) {
            return None;
        }
        visit::visit_expr_call(self, call);
        let Expr::Path(path) = ungrouped_expression(&call.func) else {
            return None;
        };
        let mut segments = path.path.segments.iter().rev();
        let method = &segments.next()?.ident;
        if segments.next()?.ident != "CorsLayer" {
            return None;
        }
        let constructor = match method.to_string().as_str() {
            "permissive" => "CorsLayer::permissive",
            "new" => "CorsLayer::new",
            "default" => "CorsLayer::default",
            "very_permissive" => "CorsLayer::very_permissive",
            _ => return None,
        };
        let permissive = method == "permissive";
        Some(CorsPolicy {
            expression: call_span(call),
            constructor,
            wildcard_origin: permissive,
            wildcard_methods: permissive,
            wildcard_headers: permissive,
            credentials: None,
            configured: true,
        })
    }

    fn visit_chain(&mut self, call: &ExprMethodCall) -> Option<(usize, Option<Span>)> {
        if self.tests.contains(call.method.span()) {
            return None;
        }
        let value = self.inspect(&call.receiver);
        for arg in production_args(&call.args, self.tests) {
            self.visit_expr(arg);
        }

        let (index, inline) = value?;
        if call.method == "clone" {
            let mut policy = self.policies[index];
            let start = call.method.span();
            policy.expression = start.join(call.paren_token.span.close()).unwrap_or(start);
            policy.configured = false;
            let index = self.policies.len();
            self.policies.push(policy);
            return Some((index, Some(policy.expression)));
        }
        let policy = &mut self.policies[index];
        let inline = inline.map(|start| {
            policy.expression = start
                .join(call.paren_token.span.close())
                .unwrap_or(policy.expression);
            policy.expression
        });
        let mut args = production_args(&call.args, self.tests);
        let arg = args.next().filter(|_| args.next().is_none());
        match call.method.to_string().as_str() {
            "allow_origin" => {
                policy.configured = true;
                policy.wildcard_origin = arg.is_some_and(is_any);
            }
            "allow_methods" => {
                policy.configured = true;
                policy.wildcard_methods = arg.is_some_and(is_any);
            }
            "allow_headers" => {
                policy.configured = true;
                policy.wildcard_headers = arg.is_some_and(is_any);
            }
            "allow_credentials" => {
                policy.configured = true;
                policy.credentials = if arg.is_some_and(is_true) {
                    call.method.span().join(call.paren_token.span.close())
                } else {
                    None
                };
            }
            _ => {}
        }
        Some((index, inline))
    }
}

fn is_any(expression: &Expr) -> bool {
    matches!(
        ungrouped_expression(expression),
        Expr::Path(path) if path.path.segments.last().is_some_and(|segment| segment.ident == "Any")
    )
}

fn is_true(argument: &Expr) -> bool {
    matches!(ungrouped_expression(argument), Expr::Lit(literal) if matches!(&literal.lit, Lit::Bool(value) if value.value))
}
