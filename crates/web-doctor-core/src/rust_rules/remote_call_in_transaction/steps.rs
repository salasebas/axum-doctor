//! Transactions and remote calls of each production function, in source order.

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, Item, Pat, Signature, Stmt};

use super::super::macro_calls;
use super::super::names::Names;
use super::super::test_context::TestCode;

pub(super) struct Function {
    pub(super) name: String,
    pub(super) steps: Vec<Step>,
}

pub(super) enum Step {
    Begin(Option<String>),
    End(String),
    RemoteCall(Span),
    Branch(Vec<Vec<Step>>),
    Loop(Vec<Step>),
    Scope(Vec<Step>),
    Exit,
}

pub(super) fn functions(
    syntax: &syn::File,
    is_remote: &dyn Fn(&ExprCall) -> bool,
) -> Vec<Function> {
    let mut finder = Finder {
        is_remote,
        tests: TestCode::find(syntax),
        names: Names::module(&syntax.items),
        functions: Vec::new(),
    };
    finder.visit_file(syntax);
    finder.functions
}

struct Finder<'a> {
    is_remote: &'a dyn Fn(&ExprCall) -> bool,
    tests: TestCode,
    names: Names,
    functions: Vec<Function>,
}

impl Finder<'_> {
    fn lower(&mut self, signature: &Signature, block: &syn::Block) {
        if self.tests.contains(signature.ident.span()) {
            return;
        }
        let mut lower = Lower {
            finder: self,
            steps: Vec::new(),
            detached: Vec::new(),
            pending: Vec::new(),
            futures: BTreeMap::new(),
        };
        lower.visit_block(block);
        let mut bodies = vec![mem::take(&mut lower.steps)];
        bodies.append(&mut lower.detached);
        for steps in bodies {
            self.functions.push(Function {
                name: signature.ident.to_string(),
                steps,
            });
        }
    }
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.lower(&function.sig, &function.block);
    }

    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        self.lower(&function.sig, &function.block);
    }

    fn visit_trait_item_fn(&mut self, function: &'ast syn::TraitItemFn) {
        if let Some(block) = &function.default {
            self.lower(&function.sig, block);
        }
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let Some((_, items)) = &module.content else {
            return;
        };
        let names = mem::replace(&mut self.names, Names::module(items));
        syn::visit::visit_item_mod(self, module);
        self.names = names;
    }
}

struct Lower<'a, 'f> {
    finder: &'a mut Finder<'f>,
    steps: Vec<Step>,
    detached: Vec<Vec<Step>>,
    /// Remote calls in the current expression that nothing has awaited yet.
    pending: Vec<Span>,
    futures: BTreeMap<String, Vec<Span>>,
}

impl Lower<'_, '_> {
    fn nested(&mut self, visit: impl FnOnce(&mut Self)) -> Vec<Step> {
        let outer = mem::take(&mut self.steps);
        visit(self);
        mem::replace(&mut self.steps, outer)
    }

    fn detach(&mut self, visit: impl FnOnce(&mut Self)) {
        let pending = mem::take(&mut self.pending);
        let futures = self.futures.clone();
        let steps = self.nested(visit);
        self.detached.push(steps);
        self.futures = futures;
        self.pending = pending;
    }

    /// Returns each pending call once and restores the calls of the outer expression.
    fn take_pending(&mut self, outer: Vec<Span>) -> Vec<Span> {
        let mut seen = BTreeSet::new();
        let mut calls = mem::replace(&mut self.pending, outer);
        calls.retain(|call| seen.insert(call.start()));
        calls
    }

    /// Visits an expression whose value the code needs at this point.
    fn run(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = mem::take(&mut self.pending);
        visit(self);
        let calls = self.take_pending(outer);
        self.steps.extend(calls.into_iter().map(Step::RemoteCall));
    }

    fn bind(&mut self, pat: &Pat, calls: Vec<Span>) {
        let mut names = BoundNames(Vec::new());
        names.visit_pat(pat);
        for name in &names.0 {
            self.futures.remove(name);
        }
        if let [name] = names.0.as_slice() {
            self.futures.insert(name.clone(), calls);
        }
    }

    fn branch(&mut self, paths: Vec<Vec<Step>>) {
        if paths.iter().any(|path| !path.is_empty()) {
            self.steps.push(Step::Branch(paths));
        }
    }

    fn end_moved(&mut self, argument: &Expr) {
        if let Expr::Path(path) = ungrouped(argument) {
            if let Some(name) = path.path.get_ident() {
                self.steps.push(Step::End(name.to_string()));
            }
        }
    }

    fn lower_macro(&mut self, invocation: &syn::Macro) {
        let awaits = invocation.path.segments.last().is_some_and(|name| {
            matches!(
                name.ident.to_string().as_str(),
                "join" | "select" | "try_join"
            )
        });
        macro_calls::visit_arguments(invocation, |argument| match argument {
            Expr::Assign(branch) if awaits => self.run(|lower| lower.visit_expr(&branch.right)),
            argument if awaits => self.run(|lower| lower.visit_expr(argument)),
            argument => self.visit_expr(argument),
        });
    }

    fn lower_method(&mut self, call: &ExprMethodCall) {
        if matches!(
            call.method.to_string().as_str(),
            "expect" | "is_err" | "is_ok" | "ok" | "unwrap"
        ) {
            self.run(|lower| syn::visit::visit_expr_method_call(lower, call));
        } else {
            syn::visit::visit_expr_method_call(self, call);
        }
        match (call.method.to_string().as_str(), call.args.len()) {
            ("begin", 0) | ("begin_with", 1) => self.steps.push(Step::Begin(None)),
            ("commit" | "rollback", 0) => self.end_moved(&call.receiver),
            ("send", 0) => self.pending.push(call.span()),
            ("send", 1) if is_mailer(&call.receiver) => {
                self.pending.push(call.span());
            }
            _ => {}
        }
        for argument in &call.args {
            self.end_moved(argument);
        }
    }
}

impl<'ast> Visit<'ast> for Lower<'_, '_> {
    fn visit_item(&mut self, item: &'ast Item) {
        self.finder.visit_item(item);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.finder
            .names
            .enter_block(block.stmts.iter().filter_map(|stmt| match stmt {
                Stmt::Item(item) => Some(item),
                _ => None,
            }));
        let futures = self.futures.clone();
        let steps = self.nested(|lower| syn::visit::visit_block(lower, block));
        self.futures = futures;
        self.finder.names.leave();
        if !steps.is_empty() {
            self.steps.push(Step::Scope(steps));
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if self.finder.tests.contains(local.span()) {
            return;
        }
        let Some(init) = &local.init else {
            return;
        };
        let first = self.steps.len();
        let outer = mem::take(&mut self.pending);
        self.visit_expr(&init.expr);
        let calls = self.take_pending(outer);
        if let Some((_, diverge)) = &init.diverge {
            let path = self.nested(|lower| lower.visit_expr(diverge));
            self.branch(vec![Vec::new(), path]);
        }
        if inspects_result(&local.pat) {
            self.steps.extend(calls.into_iter().map(Step::RemoteCall));
        } else {
            self.bind(&local.pat, calls);
        }
        let pat = match &local.pat {
            Pat::Type(pat) => &pat.pat,
            pat => pat,
        };
        if let Pat::Ident(name) = pat {
            if begins_transaction(&init.expr) {
                for step in &mut self.steps[first..] {
                    if let Step::Begin(binding) = step {
                        *binding = Some(name.ident.to_string());
                    }
                }
            }
        }
    }

    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        let pending = self.pending.len();
        syn::visit::visit_stmt(self, statement);
        if !matches!(statement, Stmt::Expr(_, None)) {
            self.pending.truncate(pending);
        }
    }

    fn visit_stmt_macro(&mut self, statement: &'ast syn::StmtMacro) {
        if !self.finder.tests.contains(statement.span()) {
            self.lower_macro(&statement.mac);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if self.finder.tests.contains(expr.span()) {
            return;
        }
        match expr {
            Expr::If(node) => {
                self.visit_expr(&node.cond);
                let then = self.nested(|lower| lower.visit_block(&node.then_branch));
                let otherwise = self.nested(|lower| {
                    if let Some((_, branch)) = &node.else_branch {
                        lower.visit_expr(branch);
                    }
                });
                self.branch(vec![then, otherwise]);
            }
            Expr::Match(node) => {
                if node.arms.iter().any(|arm| inspects_result(&arm.pat)) {
                    self.run(|lower| lower.visit_expr(&node.expr));
                } else {
                    self.visit_expr(&node.expr);
                }
                let mut paths = Vec::new();
                for arm in &node.arms {
                    if !self.finder.tests.contains(arm.span()) {
                        paths.push(self.nested(|lower| {
                            if let Some((_, guard)) = &arm.guard {
                                lower.visit_expr(guard);
                            }
                            lower.visit_expr(&arm.body);
                        }));
                    }
                }
                self.branch(paths);
            }
            Expr::ForLoop(node) => {
                self.visit_expr(&node.expr);
                let body = self.nested(|lower| lower.visit_block(&node.body));
                self.steps.push(Step::Loop(body));
            }
            Expr::While(node) => {
                let body = self.nested(|lower| {
                    lower.visit_expr(&node.cond);
                    lower.visit_block(&node.body);
                });
                self.steps.push(Step::Loop(body));
            }
            Expr::Loop(node) => {
                let body = self.nested(|lower| lower.visit_block(&node.body));
                self.steps.push(Step::Loop(body));
            }
            Expr::Closure(node) => self.detach(|lower| lower.visit_expr(&node.body)),
            Expr::Async(node) => self.detach(|lower| lower.visit_block(&node.block)),
            Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) => {
                syn::visit::visit_expr(self, expr);
                self.steps.push(Step::Exit);
            }
            Expr::Let(node) if inspects_result(&node.pat) => {
                self.run(|lower| lower.visit_expr(&node.expr));
            }
            Expr::Try(node) => self.run(|lower| lower.visit_expr(&node.expr)),
            Expr::Assign(node) => {
                let outer = mem::take(&mut self.pending);
                self.visit_expr(&node.right);
                let calls = self.take_pending(outer);
                if let Expr::Path(path) = ungrouped(&node.left) {
                    if let Some(name) = path.path.get_ident() {
                        self.futures.insert(name.to_string(), calls);
                    }
                }
            }
            Expr::Path(node) => {
                let calls = node.path.get_ident().and_then(|name| {
                    let name = name.to_string();
                    self.futures.get(&name)
                });
                self.pending.extend(calls.into_iter().flatten());
            }
            Expr::Await(node) => {
                self.run(|lower| lower.visit_expr(&node.base));
                if matches!(ungrouped(&node.base), Expr::Call(call) if (self.finder.is_remote)(call))
                {
                    self.steps.push(Step::RemoteCall(node.base.span()));
                }
            }
            Expr::MethodCall(call) => self.lower_method(call),
            Expr::Call(call) => {
                syn::visit::visit_expr(self, expr);
                let path = self.finder.names.resolve_call(call).map(|(path, _)| path);
                if path.is_some_and(|path| path == ["reqwest", "get"]) {
                    self.pending.push(call.span());
                }
                for argument in &call.args {
                    self.end_moved(argument);
                }
            }
            Expr::Macro(node) => self.lower_macro(&node.mac),
            _ => syn::visit::visit_expr(self, expr),
        }
    }
}

struct BoundNames(Vec<String>);

impl<'ast> Visit<'ast> for BoundNames {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.0.push(pat.ident.to_string());
    }
}

fn inspects_result(pat: &Pat) -> bool {
    matches!(pat, Pat::TupleStruct(pat) if pat.path.is_ident("Ok") || pat.path.is_ident("Err"))
}

fn is_mailer(expr: &Expr) -> bool {
    let name = match ungrouped(expr) {
        Expr::Path(path) => path.path.segments.last().map(|name| name.ident.to_string()),
        Expr::Field(field) => match &field.member {
            syn::Member::Named(name) => Some(name.to_string()),
            syn::Member::Unnamed(_) => None,
        },
        Expr::MethodCall(call) => Some(call.method.to_string()),
        _ => None,
    };
    name.is_some_and(|name| name.contains("mail") || name.contains("smtp"))
}

fn ungrouped(expr: &Expr) -> &Expr {
    match expr {
        Expr::Group(expr) => ungrouped(&expr.expr),
        Expr::Paren(expr) => ungrouped(&expr.expr),
        _ => expr,
    }
}

fn begins_transaction(expr: &Expr) -> bool {
    match ungrouped(expr) {
        Expr::Await(expr) => begins_transaction(&expr.base),
        Expr::Try(expr) => begins_transaction(&expr.expr),
        Expr::Match(expr) => begins_transaction(&expr.expr),
        Expr::MethodCall(call) => {
            call.method == "begin"
                || call.method == "begin_with"
                || begins_transaction(&call.receiver)
        }
        _ => false,
    }
}
