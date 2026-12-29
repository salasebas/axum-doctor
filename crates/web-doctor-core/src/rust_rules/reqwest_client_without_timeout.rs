use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, Expr, ExprCall, ExprIf, ExprMatch, Item, Pat, Stmt, Token};

use super::names::Names;
use super::test_context::{conditional_expr, is_conditional, is_test_only_expr, TestCode};
use super::{is_test_only, Source};
use crate::{
    Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity, SourceSpan,
};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "reqwest client without timeout",
        category: Category::HttpClient,
        severity: Severity::Warn,
        confidence: Confidence::Medium,
        tags: &["http-client", "reqwest"],
        explanation: "Reports async reqwest clients built without a visible total timeout. Individual requests can still set their own deadline.",
        remediation: "Set ClientBuilder::timeout, or set RequestBuilder::timeout on every request the client sends.",
    }
}

/// Reports each async reqwest client that the file builds without calling
/// `timeout` on its builder. Skips test-only code.
#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    syntax: &syn::File,
) -> Vec<Diagnostic> {
    if !file.text.contains("reqwest") {
        return Vec::new();
    }
    clients_without_timeout(syntax)
        .into_iter()
        .map(|client| {
            let start = client.span.start();
            let (line, column) = (start.line.max(1), start.column + 1);
            let mut diagnostic = metadata
                .diagnostic_builder()
                .package(file.package)
                .span(SourceSpan::new(file.path, line, column))
                .message("This reqwest client is built without a visible total timeout.")
                .evidence(super::CONSTRUCTOR, client.constructor);
            if let Some(identifier) = client.identifier {
                diagnostic = diagnostic.evidence(super::IDENTIFIER, identifier);
            }
            diagnostic
                .help("Set ClientBuilder::timeout, or set RequestBuilder::timeout on every request. Connect and read timeouts do not limit the whole request.")
                .fingerprint(format!(
                    "{}:{}:{}:{line}:{column}",
                    metadata.id, file.package, file.path
                ))
                .build()
        })
        .collect()
}

fn clients_without_timeout(file: &syn::File) -> Vec<ClientBuilder> {
    let test_code = TestCode::find(file);
    let mut visitor = ClientVisitor {
        names: Names::module(&file.items),
        bindings: Bindings::default(),
        builders: Vec::new(),
    };
    visitor.visit_file(file);
    visitor.builders.retain(|client| {
        client.built && !client.may_have_timeout && !test_code.contains(client.span)
    });
    visitor.builders
}

struct ClientBuilder {
    constructor: &'static str,
    identifier: Option<String>,
    span: Span,
    may_have_timeout: bool,
    built: bool,
}

fn initializes_binding(expr: &Expr, constructor: Span) -> bool {
    match expr {
        Expr::Paren(node) => initializes_binding(&node.expr, constructor),
        Expr::MethodCall(node) => initializes_binding(&node.receiver, constructor),
        Expr::Try(node) => initializes_binding(&node.expr, constructor),
        Expr::Array(node) => node
            .elems
            .iter()
            .any(|elem| initializes_binding(elem, constructor)),
        Expr::Tuple(node) => node
            .elems
            .iter()
            .any(|elem| initializes_binding(elem, constructor)),
        Expr::Call(node) => {
            node.span().start() == constructor.start()
                || node
                    .args
                    .iter()
                    .any(|arg| initializes_binding(arg, constructor))
        }
        _ => false,
    }
}

type BuilderIndexes = BTreeSet<usize>;

type Values = BTreeMap<String, BuilderIndexes>;

#[derive(Default)]
struct Scope {
    declared: Values,
    outer_assignments: Values,
}

#[derive(Default)]
struct Bindings(Vec<Scope>);

impl Bindings {
    fn enter(&mut self) {
        self.0.push(Scope::default());
    }

    fn leave(&mut self) -> Values {
        self.0
            .pop()
            .map(|scope| scope.outer_assignments)
            .unwrap_or_default()
    }

    fn declare(&mut self, name: String, value: BuilderIndexes) {
        if let Some(scope) = self.0.last_mut() {
            scope.declared.insert(name, value);
        }
    }

    fn get(&self, name: &str) -> Option<&BuilderIndexes> {
        self.0.iter().rev().find_map(|scope| {
            scope
                .declared
                .get(name)
                .or_else(|| scope.outer_assignments.get(name))
        })
    }

    fn take(&mut self, name: &str) -> BuilderIndexes {
        let value = self.get(name).cloned().unwrap_or_default();
        if !value.is_empty() {
            self.assign(name, BuilderIndexes::new());
        }
        value
    }

    fn assign(&mut self, name: &str, value: BuilderIndexes) {
        if let Some(scope) = self.0.last_mut() {
            let values = if scope.declared.contains_key(name) {
                &mut scope.declared
            } else {
                &mut scope.outer_assignments
            };
            values.insert(name.to_owned(), value);
        }
    }

    fn join(&mut self, paths: &[Values]) {
        for name in paths.iter().flat_map(Values::keys).collect::<BTreeSet<_>>() {
            let value = paths
                .iter()
                .filter_map(|path| path.get(name).or_else(|| self.get(name)))
                .flatten()
                .copied()
                .collect();
            self.assign(name, value);
        }
    }
}

struct ClientVisitor {
    names: Names,
    bindings: Bindings,
    builders: Vec<ClientBuilder>,
}

impl ClientVisitor {
    fn builders_from(&mut self, expr: &Expr) -> BuilderIndexes {
        if is_test_only_expr(expr) {
            return BuilderIndexes::new();
        }
        if conditional_expr(expr) {
            self.optional_path(|visitor| visitor.builders_from_enabled(expr))
        } else {
            self.builders_from_enabled(expr)
        }
    }

    fn optional_path<T>(&mut self, visit: impl FnOnce(&mut Self) -> T) -> T {
        self.bindings.enter();
        let value = visit(self);
        let path = self.bindings.leave();
        self.bindings.join(&[path, Values::new()]);
        value
    }

    fn builders_from_enabled(&mut self, expr: &Expr) -> BuilderIndexes {
        match expr {
            Expr::Paren(node) => return self.builders_from(&node.expr),
            Expr::Block(node) => return self.builders_from_block(&node.block),
            Expr::If(node) => return self.builders_from_if(node),
            Expr::Match(node) => return self.builders_from_match(node),
            Expr::Path(node) => {
                return node
                    .path
                    .get_ident()
                    .map(|name| self.bindings.take(&name.to_string()))
                    .unwrap_or_default();
            }
            Expr::Call(node) => {
                if let Some(constructor) = self.constructor(node) {
                    self.builders.push(ClientBuilder {
                        constructor,
                        identifier: None,
                        span: node.span(),
                        may_have_timeout: false,
                        built: false,
                    });
                    return BuilderIndexes::from([self.builders.len() - 1]);
                }
            }
            Expr::MethodCall(node) => {
                let builders = self.builders_from(&node.receiver);
                for argument in &node.args {
                    self.visit_expr(argument);
                }
                let built = node.method == "build";
                for &index in &builders {
                    self.builders[index].may_have_timeout |= node.method == "timeout";
                    self.builders[index].built |= built;
                }
                return if built {
                    BuilderIndexes::new()
                } else {
                    builders
                };
            }
            Expr::Assign(node) => {
                let value = self.builders_from(&node.right);
                match node.left.as_ref() {
                    Expr::Path(left) => {
                        if let Some(name) = left.path.get_ident() {
                            self.bindings.assign(&name.to_string(), value);
                        }
                    }
                    left => self.visit_expr(left),
                }
                return BuilderIndexes::new();
            }
            Expr::Reference(node) if node.mutability.is_none() => {
                self.visit_borrowed(&node.expr);
                return BuilderIndexes::new();
            }
            Expr::Let(node) => {
                self.visit_expr(&node.expr);
                self.visit_pat(&node.pat);
                return BuilderIndexes::new();
            }
            Expr::Closure(_) | Expr::ForLoop(_) | Expr::Loop(_) | Expr::While(_) => {
                self.optional_path(|visitor| syn::visit::visit_expr(visitor, expr));
                return BuilderIndexes::new();
            }
            _ => {}
        }
        syn::visit::visit_expr(self, expr);
        BuilderIndexes::new()
    }

    fn visit_borrowed(&mut self, expr: &Expr) {
        if !matches!(expr, Expr::Path(_)) {
            self.builders_from(expr);
        }
    }

    fn constructor(&self, call: &ExprCall) -> Option<&'static str> {
        let Expr::Path(function) = call.func.as_ref() else {
            return None;
        };
        if function.qself.is_some() {
            return None;
        }
        let path = self.names.resolve(&function.path)?;
        match path.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["reqwest", "Client", "builder"] => Some("reqwest::Client::builder()"),
            ["reqwest", "ClientBuilder", "new"] => Some("reqwest::ClientBuilder::new()"),
            ["reqwest", "ClientBuilder", "default"] => Some("reqwest::ClientBuilder::default()"),
            _ => None,
        }
    }

    fn builders_from_block(&mut self, block: &Block) -> BuilderIndexes {
        self.names
            .enter_block(block.stmts.iter().filter_map(|statement| match statement {
                Stmt::Item(item) => Some(item),
                _ => None,
            }));
        self.bindings.enter();
        let mut value = BuilderIndexes::new();
        for statement in &block.stmts {
            value = match statement {
                Stmt::Expr(tail, None) => self.builders_from(tail),
                _ => {
                    self.visit_stmt(statement);
                    BuilderIndexes::new()
                }
            };
        }
        let path = self.bindings.leave();
        self.bindings.join(&[path]);
        self.names.leave();
        value
    }

    fn builders_from_if(&mut self, node: &ExprIf) -> BuilderIndexes {
        self.bindings.enter();
        self.visit_expr(&node.cond);
        let mut value = self.builders_from_block(&node.then_branch);
        let then = self.bindings.leave();
        self.bindings.enter();
        if let Some((_, branch)) = &node.else_branch {
            value.extend(self.builders_from(branch));
        }
        let otherwise = self.bindings.leave();
        self.bindings.join(&[then, otherwise]);
        value
    }

    fn builders_from_match(&mut self, node: &ExprMatch) -> BuilderIndexes {
        self.visit_expr(&node.expr);
        let mut paths = Vec::new();
        let mut value = BuilderIndexes::new();
        for arm in node.arms.iter().filter(|arm| !is_test_only(&arm.attrs)) {
            self.bindings.enter();
            self.visit_pat(&arm.pat);
            if let Some((_, guard)) = &arm.guard {
                self.visit_expr(guard);
            }
            value.extend(self.builders_from(&arm.body));
            paths.push(self.bindings.leave());
        }
        self.bindings.join(&paths);
        value
    }
}

impl<'ast> Visit<'ast> for ClientVisitor {
    fn visit_item(&mut self, item: &'ast Item) {
        let outer = mem::replace(&mut self.bindings, Bindings(vec![Scope::default()]));
        syn::visit::visit_item(self, item);
        self.bindings = outer;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if let Some((_, items)) = &module.content {
            let outer = mem::replace(&mut self.names, Names::module(items));
            syn::visit::visit_item_mod(self, module);
            self.names = outer;
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.names.enter_generics(&function.sig.generics);
        syn::visit::visit_item_fn(self, function);
        self.names.leave();
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        self.names.enter_generics(&item.generics);
        syn::visit::visit_item_impl(self, item);
        self.names.leave();
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.names.enter_generics(&item.generics);
        syn::visit::visit_item_trait(self, item);
        self.names.leave();
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        self.names.enter_generics(&method.sig.generics);
        syn::visit::visit_impl_item_fn(self, method);
        self.names.leave();
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        self.names.enter_generics(&method.sig.generics);
        syn::visit::visit_trait_item_fn(self, method);
        self.names.leave();
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.builders_from_block(block);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        for index in self.builders_from(expr) {
            self.builders[index].may_have_timeout = true;
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if is_test_only(&local.attrs) {
            return;
        }
        let first_builder = self.builders.len();
        let mut value = BuilderIndexes::new();
        if let Some(init) = &local.init {
            value = if is_conditional(&local.attrs) {
                self.optional_path(|visitor| visitor.builders_from(&init.expr))
            } else {
                self.builders_from(&init.expr)
            };
            if let Some((_, diverge)) = &init.diverge {
                self.optional_path(|visitor| visitor.visit_expr(diverge));
            }
        }
        let pattern = match &local.pat {
            Pat::Type(typed) => typed.pat.as_ref(),
            pattern => pattern,
        };
        let Pat::Ident(name) = pattern else {
            return self.visit_pat(pattern);
        };
        let name = name.ident.to_string();
        if let Some(init) = &local.init {
            for (index, builder) in self.builders.iter_mut().enumerate().skip(first_builder) {
                if value.contains(&index) || initializes_binding(&init.expr, builder.span) {
                    builder.identifier.get_or_insert_with(|| name.clone());
                }
            }
        }
        if is_conditional(&local.attrs) {
            let previous = self.bindings.get(&name).into_iter().flatten();
            value.extend(previous.filter(|&&index| !self.builders[index].built));
        }
        self.bindings.declare(name, value);
    }

    fn visit_pat_ident(&mut self, pattern: &'ast syn::PatIdent) {
        self.bindings
            .declare(pattern.ident.to_string(), BuilderIndexes::new());
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        let quotes_tokens = invocation
            .path
            .segments
            .last()
            .is_some_and(|name| name.ident == "stringify" || name.ident == "quote");
        if quotes_tokens {
            return;
        }
        let arguments = invocation.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated);
        for argument in arguments.iter().flatten() {
            self.visit_borrowed(argument);
        }
    }
}
