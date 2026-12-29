use std::ops::Range;

use proc_macro2::{LineColumn, Span};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Attribute, Expr, ImplItem, Item, Meta, Token, TraitItem};

pub(super) struct TestCode(Vec<Range<LineColumn>>);

impl TestCode {
    pub(super) fn find(file: &syn::File) -> Self {
        let mut code = Self(Vec::new());
        code.skip_or(is_test_only(&file.attrs), file, |code| {
            syn::visit::visit_file(code, file);
        });
        code
    }

    pub(super) fn contains(&self, span: Span) -> bool {
        self.0.iter().any(|range| range.contains(&span.start()))
    }

    fn skip_or(&mut self, test_only: bool, node: &impl Spanned, visit: impl FnOnce(&mut Self)) {
        if test_only {
            let span = node.span();
            self.0.push(span.start()..span.end());
        } else {
            visit(self);
        }
    }
}

impl<'ast> Visit<'ast> for TestCode {
    fn visit_item(&mut self, item: &'ast Item) {
        self.skip_or(test_only_item(item), item, |code| {
            syn::visit::visit_item(code, item);
        });
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let attrs = match item {
            ImplItem::Const(item) => item.attrs.as_slice(),
            ImplItem::Fn(item) => &item.attrs,
            ImplItem::Macro(item) => &item.attrs,
            _ => &[],
        };
        self.skip_or(is_test_only(attrs), item, |code| {
            syn::visit::visit_impl_item(code, item);
        });
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let attrs = match item {
            TraitItem::Const(item) => item.attrs.as_slice(),
            TraitItem::Fn(item) => &item.attrs,
            TraitItem::Macro(item) => &item.attrs,
            _ => &[],
        };
        self.skip_or(is_test_only(attrs), item, |code| {
            syn::visit::visit_trait_item(code, item);
        });
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        self.skip_or(is_test_only(&local.attrs), local, |code| {
            syn::visit::visit_local(code, local);
        });
    }

    fn visit_stmt_macro(&mut self, statement: &'ast syn::StmtMacro) {
        self.skip_or(is_test_only(&statement.attrs), statement, |_| {});
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.skip_or(is_test_only_expr(expr), expr, |code| {
            syn::visit::visit_expr(code, expr);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.skip_or(is_test_only(&arm.attrs), arm, |code| {
            syn::visit::visit_arm(code, arm);
        });
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.skip_or(is_test_only(&field.attrs), field, |code| {
            syn::visit::visit_field_value(code, field);
        });
    }
}

fn test_only_item(item: &Item) -> bool {
    let attrs = match item {
        Item::Mod(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::Const(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        _ => return false,
    };
    is_test_only(attrs)
}

/// Returns whether attributes on this expression restrict it to tests.
#[must_use]
pub fn is_test_only_expr(expr: &Expr) -> bool {
    expr_attrs_match(expr, is_test_only)
}

pub(super) fn conditional_expr(expr: &Expr) -> bool {
    expr_attrs_match(expr, is_conditional)
}

pub(super) fn is_conditional(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("cfg"))
}

fn expr_attrs_match(expr: &Expr, matches: fn(&[Attribute]) -> bool) -> bool {
    let attrs = match expr {
        Expr::Assign(node) => return matches(&node.attrs) || expr_attrs_match(&node.left, matches),
        Expr::Binary(node) => return matches(&node.attrs) || expr_attrs_match(&node.left, matches),
        Expr::Cast(node) => return matches(&node.attrs) || expr_attrs_match(&node.expr, matches),
        Expr::Array(node) => &node.attrs,
        Expr::Async(node) => &node.attrs,
        Expr::Await(node) => &node.attrs,
        Expr::Block(node) => &node.attrs,
        Expr::Break(node) => &node.attrs,
        Expr::Call(node) => &node.attrs,
        Expr::Closure(node) => &node.attrs,
        Expr::Const(node) => &node.attrs,
        Expr::Continue(node) => &node.attrs,
        Expr::Field(node) => &node.attrs,
        Expr::ForLoop(node) => &node.attrs,
        Expr::Group(node) => &node.attrs,
        Expr::If(node) => &node.attrs,
        Expr::Index(node) => &node.attrs,
        Expr::Infer(node) => &node.attrs,
        Expr::Let(node) => &node.attrs,
        Expr::Lit(node) => &node.attrs,
        Expr::Loop(node) => &node.attrs,
        Expr::Macro(node) => &node.attrs,
        Expr::Match(node) => &node.attrs,
        Expr::MethodCall(node) => &node.attrs,
        Expr::Paren(node) => &node.attrs,
        Expr::Path(node) => &node.attrs,
        Expr::Range(node) => &node.attrs,
        Expr::RawAddr(node) => &node.attrs,
        Expr::Reference(node) => &node.attrs,
        Expr::Repeat(node) => &node.attrs,
        Expr::Return(node) => &node.attrs,
        Expr::Struct(node) => &node.attrs,
        Expr::Try(node) => &node.attrs,
        Expr::TryBlock(node) => &node.attrs,
        Expr::Tuple(node) => &node.attrs,
        Expr::Unary(node) => &node.attrs,
        Expr::Unsafe(node) => &node.attrs,
        Expr::While(node) => &node.attrs,
        Expr::Yield(node) => &node.attrs,
        _ => return false,
    };
    matches(attrs)
}

/// Returns whether these attributes restrict an item to tests.
/// A feature or platform condition alone never rules out production use.
#[must_use]
pub fn is_test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        let path = attr.path();
        path.is_ident("test")
            || (path.segments.len() == 2
                && path.segments[0].ident == "tokio"
                && path.segments[1].ident == "test")
            || (path.is_ident("cfg")
                && attr
                    .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                    .is_ok_and(|args| args.len() == 1 && requires_test(&args[0])))
    })
}

fn requires_test(cfg: &Meta) -> bool {
    let Meta::List(list) = cfg else {
        return cfg.path().is_ident("test") && matches!(cfg, Meta::Path(_));
    };
    let Ok(conditions) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
    else {
        return false;
    };
    if list.path.is_ident("all") {
        conditions.iter().any(requires_test)
    } else {
        list.path.is_ident("any") && !conditions.is_empty() && conditions.iter().all(requires_test)
    }
}
