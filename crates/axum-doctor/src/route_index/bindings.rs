use proc_macro2::{TokenStream, TokenTree};
use syn::visit::Visit;
use syn::{Block, Expr, ExprMethodCall, ExprPath, Item, Stmt};

use super::extract::method_chain;
use super::paths::expr_path_ident;

/// Uses of a router binding that the analyzer traced.
#[derive(Default)]
pub(super) struct FollowedUses {
    total: usize,
    /// Uses that passed the current value to another binding, router or return value.
    passed_on: usize,
}

impl FollowedUses {
    pub(super) fn pass_on(&mut self) {
        self.total += 1;
        self.passed_on += 1;
    }

    pub(super) fn rebind(&mut self) {
        self.total += 1;
        self.passed_on = 0;
    }

    pub(super) fn replace_value(&mut self) {
        self.passed_on = 0;
    }

    /// Whether `name` only feeds routers that the analyzer tracks elsewhere.
    pub(super) fn only_passed_on(&self, name: &str, body: &Block) -> bool {
        self.passed_on > 0 && self.total == count_uses(name, body)
    }
}

fn count_uses(name: &str, body: &Block) -> usize {
    let mut uses = BindingUses { name, count: 0 };
    uses.visit_block(body);
    uses.count
}

struct BindingUses<'a> {
    name: &'a str,
    count: usize,
}

impl BindingUses<'_> {
    fn count_tokens(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Ident(ident) if ident == self.name => self.count += 1,
                TokenTree::Group(group) => self.count_tokens(group.stream()),
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for BindingUses<'_> {
    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        if path.path.is_ident(self.name) {
            self.count += 1;
        }
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        self.count_tokens(call.tokens.clone());
    }
}

/// Lists the method calls in `statement` whose chain starts at a local binding.
pub(super) fn binding_method_calls(statement: &Stmt) -> Vec<(String, &ExprMethodCall)> {
    let mut calls = BindingMethodCalls(Vec::new());
    calls.visit_stmt(statement);
    calls.0
}

struct BindingMethodCalls<'ast>(Vec<(String, &'ast ExprMethodCall)>);

impl<'ast> Visit<'ast> for BindingMethodCalls<'ast> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        syn::visit::visit_expr_method_call(self, call);
        let (receiver, _): (&Expr, _) = method_chain(&call.receiver);
        if let Some(name) = expr_path_ident(receiver) {
            self.0.push((name, call));
        }
    }
}
