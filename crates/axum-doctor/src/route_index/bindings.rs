use std::collections::BTreeMap;

use proc_macro2::{Ident, LineColumn};
use syn::visit::Visit;
use syn::{Block, Expr, ExprMethodCall, ExprPath, Item, Stmt};

use web_doctor_core::rust_rules::TestCode;

use crate::identifiers::identifiers;

use super::extract::method_chain;
use super::paths::expr_path_ident;

pub(super) struct BindingFlow {
    assigned_at: LineColumn,
    forwarded: usize,
    discarded: usize,
}

impl BindingFlow {
    pub(super) fn assigned_at(assigned_at: LineColumn) -> Self {
        Self {
            assigned_at,
            forwarded: 0,
            discarded: 0,
        }
    }

    pub(super) fn forward(&mut self) {
        self.forwarded += 1;
    }

    pub(super) fn discard_clone(&mut self, cloned_at: LineColumn) {
        if cloned_at >= self.assigned_at {
            self.discarded += 1;
        }
    }

    pub(super) fn is_unused(&self, positions: &[LineColumn]) -> bool {
        self.uses(positions) == self.discarded
    }

    fn uses(&self, positions: &[LineColumn]) -> usize {
        positions
            .iter()
            .filter(|position| **position >= self.assigned_at)
            .count()
    }

    pub(super) fn only_forwarded(&self, positions: &[LineColumn]) -> bool {
        self.forwarded > self.discarded && self.forwarded == self.uses(positions)
    }
}

pub(super) fn binding_uses(
    body: &Block,
    test_code: &TestCode,
) -> BTreeMap<String, Vec<LineColumn>> {
    let mut uses = BindingUses {
        test_code,
        positions: BTreeMap::new(),
    };
    uses.visit_block(body);
    uses.positions
}

struct BindingUses<'a> {
    test_code: &'a TestCode,
    positions: BTreeMap<String, Vec<LineColumn>>,
}

impl BindingUses<'_> {
    fn record(&mut self, ident: &Ident) {
        if !self.test_code.contains(ident.span()) {
            self.positions
                .entry(ident.to_string())
                .or_default()
                .push(ident.span().start());
        }
    }
}

impl<'ast> Visit<'ast> for BindingUses<'_> {
    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        if let Some(name) = path.path.get_ident() {
            self.record(name);
        }
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        for name in identifiers(call.tokens.clone()) {
            self.record(&name);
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
