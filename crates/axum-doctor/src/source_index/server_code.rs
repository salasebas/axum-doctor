use std::collections::BTreeSet;
use std::ops::Range;

use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, Expr, ExprCall, ExprMethodCall, Ident, ItemFn, ItemMod, Stmt};
use web_doctor_core::rust_rules::TestCode;

use super::production_args;
use super::serve_calls::{is_serve_call, is_serve_import, names_serve};
use crate::model::UseImport;

pub(super) fn server_ranges(
    file: &syn::File,
    text: &str,
    module_path: &[String],
    uses: &[UseImport],
    test_code: &TestCode,
) -> Vec<Range<LineColumn>> {
    if !names_serve(text) && !text.contains("with_graceful_shutdown") {
        return Vec::new();
    }
    let mut collector = ServerCode {
        test_code,
        module_path: module_path.to_vec(),
        local_aliases: Vec::new(),
        serve_imports: uses
            .iter()
            .filter(|import| !import.test_only && !import.type_only && is_serve_import(import))
            .collect(),
        shutdown_functions: BTreeSet::new(),
        functions: Vec::new(),
        ranges: Vec::new(),
    };
    collector.visit_file(file);
    let ServerCode {
        shutdown_functions,
        functions,
        mut ranges,
        ..
    } = collector;
    ranges.extend(
        functions
            .into_iter()
            .filter(|(symbol, _)| shutdown_functions.contains(symbol))
            .map(|(_, function)| source_range(function)),
    );
    ranges
}

type Symbol = (Vec<String>, String);

struct ServerCode<'a> {
    test_code: &'a TestCode,
    module_path: Vec<String>,
    local_aliases: Vec<String>,
    serve_imports: Vec<&'a UseImport>,
    shutdown_functions: BTreeSet<Symbol>,
    functions: Vec<(Symbol, &'a ItemFn)>,
    ranges: Vec<Range<LineColumn>>,
}

impl ServerCode<'_> {
    fn symbol(&self, name: &Ident) -> Symbol {
        (self.module_path.clone(), name.to_string())
    }
}

impl<'ast> Visit<'ast> for ServerCode<'ast> {
    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        if self.test_code.contains(function.sig.ident.span()) {
            return;
        }
        let symbol = self.symbol(&function.sig.ident);
        self.functions.push((symbol, function));
        syn::visit::visit_item_fn(self, function);
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        if self.test_code.contains(module.ident.span()) {
            return;
        }
        let outer = std::mem::take(&mut self.local_aliases);
        self.module_path.push(module.ident.to_string());
        syn::visit::visit_item_mod(self, module);
        self.module_path.pop();
        self.local_aliases = outer;
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = self.local_aliases.len();
        for statement in &block.stmts {
            let item = match statement {
                Stmt::Item(syn::Item::Use(item)) if !self.test_code.contains(item.span()) => item,
                _ => continue,
            };
            let imports =
                super::imports_of(item, &[], false, crate::model::SourceSpan::new("", 1, 1));
            self.local_aliases.extend(
                imports
                    .into_iter()
                    .filter(|import| !import.type_only && import.target == ["axum", "serve"])
                    .map(|import| import.alias),
            );
        }
        let aliases = self
            .serve_imports
            .iter()
            .filter(|import| import.module_path == self.module_path)
            .map(|import| import.alias.as_str())
            .chain(self.local_aliases.iter().map(String::as_str))
            .collect::<BTreeSet<_>>();
        let serves = |statement: &Stmt| {
            let mut search = ServeCall {
                test_code: self.test_code,
                aliases: &aliases,
                found: false,
            };
            search.visit_stmt(statement);
            search.found
        };
        if block.stmts.iter().any(serves) {
            let ranges = block
                .stmts
                .iter()
                .filter(|statement| !self.test_code.contains(statement.span()))
                .filter(|statement| is_macro(statement) || serves(statement))
                .map(source_range);
            self.ranges.extend(ranges);
        }
        syn::visit::visit_block(self, block);
        self.local_aliases.truncate(outer);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if self.test_code.contains(call.method.span()) {
            return;
        }
        if let Some(name) = shutdown_function(call, self.test_code) {
            self.shutdown_functions.insert(self.symbol(name));
        }
        syn::visit::visit_expr_method_call(self, call);
    }
}

fn shutdown_function<'a>(call: &'a ExprMethodCall, tests: &'a TestCode) -> Option<&'a Ident> {
    if call.method != "with_graceful_shutdown" {
        return None;
    }
    let Expr::Call(signal) = production_args(&call.args, tests).next()? else {
        return None;
    };
    let Expr::Path(function) = signal.func.as_ref() else {
        return None;
    };
    function.path.get_ident()
}

struct ServeCall<'a> {
    test_code: &'a TestCode,
    aliases: &'a BTreeSet<&'a str>,
    found: bool,
}

impl<'ast> Visit<'ast> for ServeCall<'_> {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if self.test_code.contains(call.paren_token.span.open()) {
            return;
        }
        self.found |= is_serve_call(call, |name| self.aliases.contains(name));
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_block(&mut self, _: &'ast Block) {}

    fn visit_arm(&mut self, _: &'ast syn::Arm) {}

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_item(&mut self, _: &'ast syn::Item) {}
}

fn is_macro(statement: &Stmt) -> bool {
    matches!(statement, Stmt::Macro(_) | Stmt::Expr(Expr::Macro(_), _))
}

fn source_range(node: &impl Spanned) -> Range<LineColumn> {
    let span = node.span();
    span.start()..span.end()
}
