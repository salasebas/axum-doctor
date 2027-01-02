use std::collections::BTreeSet;

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};
use syn::{BinOp, Expr, ExprMethodCall, Item, Macro, PatIdent};
use web_doctor_engine::resolution::last_segment;

#[derive(Default)]
pub(super) struct Changes {
    pub(super) replaced: BTreeSet<String>,
    pub(super) called: BTreeSet<String>,
    pub(super) pushed: BTreeSet<String>,
    declared: BTreeSet<String>,
}

impl Changes {
    pub(super) fn in_expression(expr: &Expr) -> Self {
        let mut changes = Self::default();
        changes.visit_expr(expr);
        for names in [
            &mut changes.replaced,
            &mut changes.called,
            &mut changes.pushed,
        ] {
            names.retain(|name| !changes.declared.contains(name));
        }
        changes
    }
}

impl<'ast> Visit<'ast> for Changes {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let changed = match expr {
            Expr::Assign(node) => variable_of(&node.left),
            Expr::Binary(node) if is_assignment(&node.op) => variable_of(&node.left),
            Expr::Reference(node) if node.mutability.is_some() => variable_of(&node.expr),
            _ => None,
        };
        self.replaced.extend(changed);
        visit::visit_expr(self, expr);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if let Some(name) = variable_of(&call.receiver) {
            if call.method == "push" {
                self.pushed.insert(name);
            } else if !only_reads(&call.method.to_string()) {
                self.called.insert(name);
            }
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, call: &'ast Macro) {
        if !is_reading_macro(call) {
            self.called.extend(names_in(call.tokens.clone()));
        }
    }

    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        self.declared.insert(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }
}

pub(super) fn variable_of(place: &Expr) -> Option<String> {
    match place {
        Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
        Expr::Field(node) => variable_of(&node.base),
        Expr::Group(node) => variable_of(&node.expr),
        Expr::Index(node) => variable_of(&node.expr),
        Expr::Paren(node) => variable_of(&node.expr),
        Expr::Reference(node) => variable_of(&node.expr),
        Expr::Unary(node) => variable_of(&node.expr),
        _ => None,
    }
}

pub(super) fn is_assignment(operator: &BinOp) -> bool {
    matches!(
        operator,
        BinOp::AddAssign(_)
            | BinOp::SubAssign(_)
            | BinOp::MulAssign(_)
            | BinOp::DivAssign(_)
            | BinOp::RemAssign(_)
            | BinOp::BitXorAssign(_)
            | BinOp::BitAndAssign(_)
            | BinOp::BitOrAssign(_)
            | BinOp::ShlAssign(_)
            | BinOp::ShrAssign(_)
    )
}

pub(super) fn only_reads(method: &str) -> bool {
    method.starts_with("to_")
        || method.starts_with("trim")
        || matches!(
            method,
            "as_bytes"
                | "as_ref"
                | "as_slice"
                | "as_str"
                | "chars"
                | "clone"
                | "concat"
                | "contains"
                | "ends_with"
                | "expect"
                | "first"
                | "get"
                | "into"
                | "into_iter"
                | "is_empty"
                | "iter"
                | "join"
                | "last"
                | "len"
                | "replace"
                | "split"
                | "starts_with"
                | "strip_prefix"
                | "strip_suffix"
                | "unwrap"
        )
}

pub(super) fn is_reading_macro(call: &Macro) -> bool {
    matches!(
        last_segment(&call.path).as_str(),
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "concat"
            | "debug"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "eprint"
            | "eprintln"
            | "error"
            | "format"
            | "format_args"
            | "info"
            | "json"
            | "log"
            | "matches"
            | "print"
            | "println"
            | "trace"
            | "warn"
    )
}

pub(super) fn names_in(tokens: TokenStream) -> Vec<String> {
    let mut names = Vec::new();
    let mut is_borrowed = false;
    for token in tokens {
        let follows_borrow = std::mem::replace(
            &mut is_borrowed,
            matches!(&token, TokenTree::Punct(punct) if punct.as_char() == '&'),
        );
        match token {
            TokenTree::Ident(name) if !follows_borrow => names.push(name.to_string()),
            TokenTree::Group(group) => names.extend(names_in(group.stream())),
            _ => {}
        }
    }
    names
}
