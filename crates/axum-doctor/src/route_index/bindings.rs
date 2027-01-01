use std::collections::BTreeMap;

use proc_macro2::Ident;
use syn::visit::Visit;
use syn::{Block, Expr, ExprMethodCall, ExprPath, Item, Stmt};

use web_doctor_core::rust_rules::TestCode;

use crate::identifiers::identifiers;

use super::extract::method_chain;
use super::paths::expr_path_ident;

#[derive(Default)]
pub(super) struct FollowedUses {
    total: usize,
    forwarded: usize,
}

impl FollowedUses {
    pub(super) fn forward(&mut self) {
        self.total += 1;
        self.forwarded += 1;
    }

    pub(super) fn rebind(&mut self) {
        self.total += 1;
        self.forwarded = 0;
    }

    pub(super) fn replace_value(&mut self) {
        self.forwarded = 0;
    }

    pub(super) fn only_forwarded(&self, uses: usize) -> bool {
        self.forwarded > 0 && self.total == uses
    }
}

pub(super) fn count_uses(body: &Block, test_code: &TestCode) -> BTreeMap<String, usize> {
    let mut uses = BindingUses {
        test_code,
        counts: BTreeMap::new(),
    };
    uses.visit_block(body);
    uses.counts
}

struct BindingUses<'a> {
    test_code: &'a TestCode,
    counts: BTreeMap<String, usize>,
}

impl BindingUses<'_> {
    fn count(&mut self, ident: &Ident) {
        if !self.test_code.contains(ident.span()) {
            *self.counts.entry(ident.to_string()).or_default() += 1;
        }
    }
}

impl<'ast> Visit<'ast> for BindingUses<'_> {
    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        if let Some(name) = path.path.get_ident() {
            self.count(name);
        }
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        for name in identifiers(call.tokens.clone()) {
            self.count(&name);
        }
    }
}

#[derive(Default)]
pub(super) struct UnfollowedCode<'ast> {
    pub(super) binding_calls: Vec<(String, &'ast ExprMethodCall)>,
    pub(super) returns: Vec<&'ast Expr>,
}

impl<'ast> UnfollowedCode<'ast> {
    pub(super) fn new(statement: &'ast Stmt) -> Self {
        let mut code = Self::default();
        code.visit_stmt(statement);
        code
    }
}

impl<'ast> Visit<'ast> for UnfollowedCode<'ast> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        let returns = self.returns.len();
        syn::visit::visit_expr_closure(self, closure);
        self.returns.truncate(returns);
    }

    fn visit_expr_async(&mut self, block: &'ast syn::ExprAsync) {
        let returns = self.returns.len();
        syn::visit::visit_expr_async(self, block);
        self.returns.truncate(returns);
    }

    fn visit_expr_return(&mut self, expr: &'ast syn::ExprReturn) {
        syn::visit::visit_expr_return(self, expr);
        self.returns.extend(expr.expr.as_deref());
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        syn::visit::visit_expr_method_call(self, call);
        let (receiver, _) = method_chain(&call.receiver);
        if let Some(name) = expr_path_ident(receiver) {
            self.binding_calls.push((name, call));
        }
    }
}
