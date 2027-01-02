use std::borrow::Cow;
use std::ops::Range;

use proc_macro2::{LineColumn, Span};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Attribute, Expr, ImplItem, Item, Meta, Stmt, Token, TraitItem};

/// Test-only syntax ranges in one source file.
#[derive(Default)]
pub struct TestCode(Vec<Range<LineColumn>>);

impl TestCode {
    #[must_use]
    pub fn find(file: &syn::File) -> Self {
        Self::matching(file, is_test_only)
    }

    /// Finds syntax that only tests or debug builds compile.
    pub(super) fn with_debug_code(file: &syn::File) -> Self {
        Self::matching(file, |attrs| {
            is_test_only(attrs) || cfg_requires(attrs, &["test", "debug_assertions"])
        })
    }

    fn matching(file: &syn::File, excludes: fn(&[Attribute]) -> bool) -> Self {
        let mut finder = Finder {
            excludes,
            ranges: Vec::new(),
        };
        finder.skip_or(&file.attrs, file, |finder| {
            syn::visit::visit_file(finder, file);
        });
        finder.ranges.sort_unstable_by_key(|range| range.start);
        Self(finder.ranges)
    }

    /// Adds the test-only syntax of an expression parsed from a macro.
    pub(super) fn add_expression(&mut self, expr: &Expr) {
        let mut finder = Finder {
            excludes: is_test_only,
            ranges: Vec::new(),
        };
        finder.visit_expr(expr);
        self.0.append(&mut finder.ranges);
    }

    /// Returns whether the span starts inside test-only syntax.
    #[must_use]
    pub fn contains(&self, span: Span) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let start = span.start();
        let index = self.0.partition_point(|range| range.end <= start);
        self.0
            .get(index)
            .is_some_and(|range| range.contains(&start))
    }

    /// Returns whether the node starts inside test-only syntax.
    ///
    /// Finding where a node starts tokenizes all of it, so this skips that when the file has no
    /// test-only syntax.
    #[must_use]
    pub fn contains_node(&self, node: &impl Spanned) -> bool {
        !self.0.is_empty() && self.contains(node.span())
    }

    /// Blanks test-only syntax in the original source, preserving lines and character columns.
    #[must_use]
    pub fn mask<'s>(&self, text: &'s str) -> Cow<'s, str> {
        if self.0.is_empty() {
            return Cow::Borrowed(text);
        }
        Cow::Owned(mask_ranges(
            text,
            LineColumn { line: 1, column: 0 },
            &self.0,
        ))
    }

    /// Returns the span's source text with test-only syntax blanked out.
    #[must_use]
    pub fn masked_source_text(&self, span: Span) -> Option<String> {
        let text = span.source_text()?;
        if self.0.is_empty() {
            return Some(text);
        }
        let start = span.start();
        let index = self.0.partition_point(|range| range.end <= start);
        let ranges = &self.0[index..];
        if ranges.first().is_some_and(|range| range.start < span.end()) {
            return Some(mask_ranges(&text, start, ranges));
        }
        Some(text)
    }
}

struct Finder {
    excludes: fn(&[Attribute]) -> bool,
    ranges: Vec<Range<LineColumn>>,
}

impl Finder {
    fn skip_or(&mut self, attrs: &[Attribute], node: &impl Spanned, visit: impl FnOnce(&mut Self)) {
        self.skip_if((self.excludes)(attrs), node, visit);
    }

    fn skip_if(&mut self, excluded: bool, node: &impl Spanned, visit: impl FnOnce(&mut Self)) {
        if excluded {
            let span = node.span();
            self.ranges.push(span.start()..span.end());
        } else {
            visit(self);
        }
    }
}

fn mask_ranges(text: &str, mut position: LineColumn, ranges: &[Range<LineColumn>]) -> String {
    let mut masked = String::with_capacity(text.len());
    let mut ranges = ranges.iter().peekable();
    for ch in text.chars() {
        while ranges.peek().is_some_and(|range| range.end <= position) {
            ranges.next();
        }
        if ch == '\n' {
            masked.push(ch);
            position.line += 1;
            position.column = 0;
        } else if masked.is_empty() && ch == '\u{feff}' {
            masked.push(ch);
        } else {
            let excluded = ranges.peek().is_some_and(|range| range.contains(&position));
            masked.push(if excluded && ch != '\r' { ' ' } else { ch });
            position.column += 1;
        }
    }
    masked
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item(&mut self, item: &'ast Item) {
        self.skip_or(item_attrs(item), item, |finder| {
            syn::visit::visit_item(finder, item);
        });
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let attrs = match item {
            ImplItem::Const(item) => item.attrs.as_slice(),
            ImplItem::Fn(item) => &item.attrs,
            ImplItem::Macro(item) => &item.attrs,
            ImplItem::Type(item) => &item.attrs,
            _ => &[],
        };
        self.skip_or(attrs, item, |finder| {
            syn::visit::visit_impl_item(finder, item);
        });
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let attrs = match item {
            TraitItem::Const(item) => item.attrs.as_slice(),
            TraitItem::Fn(item) => &item.attrs,
            TraitItem::Macro(item) => &item.attrs,
            TraitItem::Type(item) => &item.attrs,
            _ => &[],
        };
        self.skip_or(attrs, item, |finder| {
            syn::visit::visit_trait_item(finder, item);
        });
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        self.skip_or(&local.attrs, local, |finder| {
            syn::visit::visit_local(finder, local);
        });
    }

    fn visit_fn_arg(&mut self, argument: &'ast syn::FnArg) {
        let attrs = match argument {
            syn::FnArg::Receiver(receiver) => &receiver.attrs,
            syn::FnArg::Typed(argument) => &argument.attrs,
        };
        self.skip_or(attrs, argument, |finder| {
            syn::visit::visit_fn_arg(finder, argument);
        });
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        self.skip_or(&field.attrs, field, |finder| {
            syn::visit::visit_field(finder, field);
        });
    }

    fn visit_variant(&mut self, variant: &'ast syn::Variant) {
        self.skip_or(&variant.attrs, variant, |finder| {
            syn::visit::visit_variant(finder, variant);
        });
    }

    fn visit_stmt_macro(&mut self, statement: &'ast syn::StmtMacro) {
        self.skip_or(&statement.attrs, statement, |_| {});
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.skip_if(expr_attrs_match(expr, self.excludes), expr, |finder| {
            syn::visit::visit_expr(finder, expr);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.skip_or(&arm.attrs, arm, |finder| {
            syn::visit::visit_arm(finder, arm);
        });
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.skip_or(&field.attrs, field, |finder| {
            syn::visit::visit_field_value(finder, field);
        });
    }
}

fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

/// Returns whether attributes on this expression restrict it to tests.
#[must_use]
pub fn is_test_only_expr(expr: &Expr) -> bool {
    expr_attrs_match(expr, is_test_only)
}

/// Returns whether a `cfg` attribute controls whether this expression is compiled.
#[must_use]
pub fn is_conditional_expr(expr: &Expr) -> bool {
    expr_attrs_match(expr, is_conditional)
}

/// Returns whether a `cfg` attribute controls whether this statement is compiled.
#[must_use]
pub fn is_conditional_statement(statement: &Stmt) -> bool {
    match statement {
        Stmt::Local(local) => is_conditional(&local.attrs),
        Stmt::Expr(expr, _) => is_conditional_expr(expr),
        Stmt::Macro(call) => is_conditional(&call.attrs),
        Stmt::Item(_) => false,
    }
}

/// Returns whether these attributes include a `cfg` condition.
#[must_use]
pub fn is_conditional(attrs: &[Attribute]) -> bool {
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
    }) || cfg_requires(attrs, &["test"])
}

/// Returns whether a `cfg` attribute holds only when one of these flags is set.
fn cfg_requires(attrs: &[Attribute], flags: &[&str]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                .is_ok_and(|args| args.len() == 1 && requires(&args[0], flags))
    })
}

fn requires(cfg: &Meta, flags: &[&str]) -> bool {
    let list = match cfg {
        Meta::Path(path) => return flags.iter().any(|flag| path.is_ident(flag)),
        Meta::List(list) => list,
        Meta::NameValue(_) => return false,
    };
    let Ok(conditions) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
    else {
        return false;
    };
    let mut conditions = conditions.iter().map(|cfg| requires(cfg, flags));
    if list.path.is_ident("all") {
        conditions.any(|required| required)
    } else {
        list.path.is_ident("any") && conditions.len() > 0 && conditions.all(|required| required)
    }
}
