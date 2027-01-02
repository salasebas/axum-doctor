use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprMethodCall, Ident, Lit, Pat, Stmt};
use web_doctor_core::rust_rules::{
    is_conditional_statement, is_test_only_expr, visit_macro_arguments,
};
use web_doctor_engine::exits::{ends_process, macro_may_leave};
use web_doctor_engine::model::SourceFile;
use web_doctor_engine::source_index::{production_args, ungrouped_expression};

use crate::route_index::method_span;
use crate::rules::helpers::{location, Location};

const MAX_CHOICES: usize = 64;

/// Returns the policies of the layers that the calls in `router_layers` apply.
pub(super) fn applied_cors_policies(
    file: &SourceFile,
    router_layers: &BTreeSet<Location<'_>>,
) -> Vec<CorsPolicy> {
    let Some(parsed) = file.parsed() else {
        return Vec::new();
    };
    if !file.text.contains("CorsLayer") {
        return Vec::new();
    }
    let mut collector = CorsPolicies {
        file,
        router_layers,
        applied: Vec::new(),
        scopes: vec![Scope::default()],
        branch: 0,
        exits: 0,
    };
    collector.visit_file(parsed);
    collector.applied
}

struct CorsPolicies<'a> {
    file: &'a SourceFile,
    router_layers: &'a BTreeSet<Location<'a>>,
    applied: Vec<CorsPolicy>,
    scopes: Vec<Scope>,
    branch: usize,
    exits: usize,
}

#[derive(Default)]
struct Scope {
    bindings: BTreeMap<String, Option<Value>>,
    branch: usize,
}

/// A layer that has one of `policies`. `choice` is the point that joined them.
#[derive(Clone)]
struct Value {
    policies: Vec<CorsPolicy>,
    choice: Option<Point>,
}

/// Any policy of a choice may reach later code with the same point.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Point {
    branch: usize,
    exits: usize,
}

#[derive(Clone, Copy)]
pub(super) struct CorsPolicy {
    wildcard_origin: bool,
    wildcard_methods: bool,
    wildcard_headers: bool,
    wildcard_exposed_headers: bool,
    credentials: Option<Span>,
}

impl CorsPolicy {
    pub(super) fn wildcards(&self) -> impl Iterator<Item = &'static str> {
        [
            (self.wildcard_origin, "origin"),
            (self.wildcard_methods, "method"),
            (self.wildcard_headers, "request header"),
            (self.wildcard_exposed_headers, "exposed header"),
        ]
        .into_iter()
        .filter_map(|(is_wildcard, name)| is_wildcard.then_some(name))
    }

    fn apply(&mut self, setting: Setting) {
        match setting {
            Setting::Origin(is_wildcard) => self.wildcard_origin = is_wildcard,
            Setting::Methods(is_wildcard) => self.wildcard_methods = is_wildcard,
            Setting::Headers(is_wildcard) => self.wildcard_headers = is_wildcard,
            Setting::ExposedHeaders(is_wildcard) => self.wildcard_exposed_headers = is_wildcard,
            Setting::Credentials(enabled) => self.credentials = enabled,
        }
    }

    pub(super) fn wildcard_credentials(&self) -> Option<Span> {
        self.credentials
            .filter(|_| self.wildcards().next().is_some())
    }
}

impl<'ast> Visit<'ast> for CorsPolicies<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let scopes = std::mem::replace(&mut self.scopes, vec![Scope::default()]);
        let branch = std::mem::take(&mut self.branch);
        visit::visit_item(self, item);
        self.scopes = scopes;
        self.branch = branch;
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.inspect(expr);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.inspect_block(block);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if self.file.test_code.contains_node(local) {
            return;
        }
        let value = local
            .init
            .as_ref()
            .and_then(|init| self.inspect(&init.expr));
        if let Some((_, otherwise)) = local.init.as_ref().and_then(|init| init.diverge.as_ref()) {
            self.in_branch(|policies| policies.inspect(otherwise));
        }
        self.visit_pat(&local.pat);
        if let (Some(name), Some(value)) = (bound_name(&local.pat), value) {
            self.replace(name, Some(value));
        }
    }

    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.bindings.insert(pat.ident.to_string(), None);
        }
        visit::visit_pat_ident(self, pat);
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        let value = self.inspect(&assign.right);
        if let Some(name) = local_name(&assign.left) {
            self.replace(name, value);
        } else {
            self.visit_expr(&assign.left);
        }
    }

    fn visit_expr_reference(&mut self, reference: &'ast syn::ExprReference) {
        visit::visit_expr_reference(self, reference);
        if reference.mutability.is_some() {
            if let Some(name) = local_name(&reference.expr) {
                self.replace(name, None);
            }
        }
    }

    fn visit_expr_return(&mut self, exit: &'ast syn::ExprReturn) {
        visit::visit_expr_return(self, exit);
        self.exits += 1;
    }

    fn visit_expr_break(&mut self, exit: &'ast syn::ExprBreak) {
        visit::visit_expr_break(self, exit);
        self.exits += 1;
    }

    fn visit_expr_continue(&mut self, _: &'ast syn::ExprContinue) {
        self.exits += 1;
    }

    fn visit_expr_try(&mut self, exit: &'ast syn::ExprTry) {
        visit::visit_expr_try(self, exit);
        self.exits += usize::from(self.branch > 0);
    }

    fn visit_expr_let(&mut self, condition: &'ast syn::ExprLet) {
        self.visit_expr(&condition.expr);
        self.visit_pat(&condition.pat);
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.in_branch(|policies| visit::visit_expr_closure(policies, closure));
    }

    fn visit_expr_for_loop(&mut self, repeat: &'ast syn::ExprForLoop) {
        self.visit_expr(&repeat.expr);
        self.in_branch(|policies| {
            policies.visit_pat(&repeat.pat);
            policies.visit_block(&repeat.body);
        });
    }

    fn visit_expr_while(&mut self, repeat: &'ast syn::ExprWhile) {
        self.in_branch(|policies| visit::visit_expr_while(policies, repeat));
    }

    fn visit_expr_loop(&mut self, repeat: &'ast syn::ExprLoop) {
        self.in_branch(|policies| visit::visit_expr_loop(policies, repeat));
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if !self.file.test_code.contains(invocation.path.span()) {
            visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
            self.exits += usize::from(macro_may_leave(invocation));
        }
    }
}

impl CorsPolicies<'_> {
    fn inspect(&mut self, expr: &Expr) -> Option<Value> {
        if self.file.test_code.contains_node(expr) || is_test_only_expr(expr) {
            return None;
        }
        match ungrouped_expression(expr) {
            Expr::Call(call) => {
                let policy = self.visit_constructor(call)?;
                Some(Value {
                    policies: vec![policy],
                    choice: None,
                })
            }
            Expr::MethodCall(call) => self.visit_chain(call),
            expr @ Expr::Path(_) => self
                .binding(&local_name(expr)?.to_string())
                .filter(|value| value.choice.is_none_or(|choice| choice == self.point())),
            Expr::Block(block) => self.inspect_block(&block.block),
            Expr::If(choice) => {
                let accepted = self.in_branch(|policies| {
                    policies.visit_expr(&choice.cond);
                    policies.inspect_block(&choice.then_branch)
                });
                let otherwise = choice.else_branch.as_ref().and_then(|(_, otherwise)| {
                    self.in_branch(|policies| policies.inspect(otherwise))
                });
                self.join(vec![accepted, otherwise])
            }
            Expr::Match(choice) => {
                self.visit_expr(&choice.expr);
                let arms = choice.arms.iter().map(|arm| {
                    self.in_branch(|policies| {
                        policies.visit_pat(&arm.pat);
                        if let Some((_, guard)) = &arm.guard {
                            policies.visit_expr(guard);
                        }
                        policies.inspect(&arm.body)
                    })
                });
                let arms = arms.collect::<Vec<_>>();
                self.join(arms)
            }
            expr => {
                visit::visit_expr(self, expr);
                None
            }
        }
    }

    fn inspect_block(&mut self, block: &syn::Block) -> Option<Value> {
        self.in_scope(|policies| {
            let mut results = Vec::new();
            for statement in &block.stmts {
                let is_conditional = is_conditional_statement(statement);
                policies.branch += usize::from(is_conditional);
                if let Stmt::Expr(expr, None) = statement {
                    results.extend(policies.inspect(expr).map(Some));
                } else {
                    policies.visit_stmt(statement);
                }
                policies.branch -= usize::from(is_conditional);
            }
            policies.join(results)
        })
    }

    fn in_branch<T>(&mut self, visit: impl FnOnce(&mut Self) -> T) -> T {
        self.branch += 1;
        let result = self.in_scope(visit);
        self.branch -= 1;
        result
    }

    fn in_scope<T>(&mut self, visit: impl FnOnce(&mut Self) -> T) -> T {
        self.scopes.push(Scope {
            bindings: BTreeMap::new(),
            branch: self.branch,
        });
        let result = visit(self);
        self.scopes.pop();
        result
    }

    const fn point(&self) -> Point {
        Point {
            branch: self.branch,
            exits: self.exits,
        }
    }

    fn binding(&self, name: &str) -> Option<Value> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.bindings.get(name).cloned())
            .flatten()
    }

    /// Follows an assignment, unless it only happens on some paths.
    fn replace(&mut self, name: &Ident, value: Option<Value>) {
        let branch = self.branch;
        let binding = self.scopes.iter_mut().rev().find_map(|scope| {
            let binding = scope.bindings.get_mut(&name.to_string())?;
            Some((scope.branch, binding))
        });
        if let Some((scope_branch, binding)) = binding {
            *binding = value.filter(|_| scope_branch == branch);
        }
    }

    fn join(&self, mut results: Vec<Option<Value>>) -> Option<Value> {
        if results.len() == 1 {
            return results.pop()?;
        }
        let policies = results
            .into_iter()
            .flatten()
            .flat_map(|value| value.policies)
            .collect::<Vec<_>>();
        (1..=MAX_CHOICES)
            .contains(&policies.len())
            .then_some(Value {
                policies,
                choice: Some(self.point()),
            })
    }

    /// Records the policies in a layer that a router applies, including those in tuples and
    /// `ServiceBuilder` chains.
    fn apply(&mut self, layer: &Expr) {
        match ungrouped_expression(layer) {
            Expr::Tuple(layers) => layers.elems.iter().for_each(|layer| self.apply(layer)),
            Expr::MethodCall(call) if call.method == "layer" => {
                self.apply(&call.receiver);
                for layer in production_args(&call.args, &self.file.test_code) {
                    self.apply(layer);
                }
            }
            _ => {
                if let Some(layer) = self.inspect(layer) {
                    self.applied.extend(layer.policies);
                }
            }
        }
    }

    fn is_router_layer(&self, call: &ExprMethodCall) -> bool {
        matches!(call.method.to_string().as_str(), "layer" | "route_layer")
            && self
                .router_layers
                .contains(&location(&method_span(self.file, call)))
    }

    fn visit_constructor(&mut self, call: &ExprCall) -> Option<CorsPolicy> {
        if self.file.test_code.contains(call.paren_token.span.open()) {
            return None;
        }
        visit::visit_expr_call(self, call);
        self.exits += usize::from(ends_process(call));
        let Expr::Path(path) = ungrouped_expression(&call.func) else {
            return None;
        };
        let mut segments = path.path.segments.iter().rev();
        let method = &segments.next()?.ident;
        if segments.next()?.ident != "CorsLayer" {
            return None;
        }
        let permissive = match method.to_string().as_str() {
            "permissive" => true,
            "new" | "default" | "very_permissive" => false,
            _ => return None,
        };
        Some(CorsPolicy {
            wildcard_origin: permissive,
            wildcard_methods: permissive,
            wildcard_headers: permissive,
            wildcard_exposed_headers: permissive,
            credentials: None,
        })
    }

    fn visit_chain(&mut self, call: &ExprMethodCall) -> Option<Value> {
        if self.file.test_code.contains(call.method.span()) {
            return None;
        }
        let value = self.inspect(&call.receiver);
        let is_router_layer = self.is_router_layer(call);
        for arg in production_args(&call.args, &self.file.test_code) {
            if is_router_layer {
                self.apply(arg);
            } else {
                self.visit_expr(arg);
            }
        }

        let mut value = value?;
        let mut args = production_args(&call.args, &self.file.test_code);
        let arg = args.next().filter(|_| args.next().is_none());
        let Some(setting) = Setting::new(call, arg) else {
            if matches!(
                call.method.to_string().as_str(),
                "allow_private_network" | "clone" | "max_age" | "vary"
            ) {
                return Some(value);
            }
            if let Some(name) = local_name(&call.receiver) {
                self.replace(name, None);
            }
            return None;
        };
        for policy in &mut value.policies {
            policy.apply(setting);
        }
        Some(value)
    }
}

#[derive(Clone, Copy)]
enum Setting {
    Origin(bool),
    Methods(bool),
    Headers(bool),
    ExposedHeaders(bool),
    Credentials(Option<Span>),
}

impl Setting {
    fn new(call: &ExprMethodCall, arg: Option<&Expr>) -> Option<Self> {
        let is_wildcard = arg.is_some_and(is_any);
        Some(match call.method.to_string().as_str() {
            "allow_origin" => Self::Origin(is_wildcard),
            "allow_methods" => Self::Methods(is_wildcard),
            "allow_headers" => Self::Headers(is_wildcard),
            "expose_headers" => Self::ExposedHeaders(is_wildcard),
            "allow_credentials" => Self::Credentials(
                arg.filter(|arg| is_true(arg))
                    .and_then(|_| call.method.span().join(call.paren_token.span.close())),
            ),
            _ => return None,
        })
    }
}

fn bound_name(pat: &Pat) -> Option<&Ident> {
    match pat {
        Pat::Ident(pat) => Some(&pat.ident),
        Pat::Type(pat) => bound_name(&pat.pat),
        Pat::Paren(pat) => bound_name(&pat.pat),
        _ => None,
    }
}

fn local_name(expr: &Expr) -> Option<&Ident> {
    let Expr::Path(path) = ungrouped_expression(expr) else {
        return None;
    };
    path.path.get_ident()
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
