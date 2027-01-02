use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, Item, ItemMod, Local, Stmt};
use web_doctor_core::rust_rules::{is_test_only_expr, visit_macro_arguments, TestCode};

use super::{call_span, imports_of, production_args, ungrouped_expression, LocalValues};
use crate::model::{SourceSpan, UseImport};

#[derive(Clone, Copy)]
pub(crate) struct ServeCall {
    pub(crate) span: Span,
    pub(crate) graceful_shutdown: bool,
    pub(crate) awaited_without_shutdown: bool,
}

pub(super) fn serve_calls(
    syntax: &syn::File,
    text: &str,
    module_path: &[String],
    imports: &[UseImport],
    tests: &TestCode,
) -> Vec<ServeCall> {
    if !names_serve(text) {
        return Vec::new();
    }
    let mut visitor = ServeCalls {
        tests,
        imports,
        module_path: module_path.to_vec(),
        local_imports: Vec::new(),
        bindings: LocalValues::default(),
        calls: Vec::new(),
    };
    visitor.visit_file(syntax);
    visitor.calls
}

/// Returns whether `text` has the whole word `serve`, which every serve call or import needs.
pub(super) fn names_serve(text: &str) -> bool {
    let continues_word = |ch: char| ch == '_' || ch.is_alphanumeric();
    text.match_indices("serve").any(|(start, word)| {
        !text[..start].ends_with(continues_word)
            && !text[start + word.len()..].starts_with(continues_word)
    })
}

struct ServeCalls<'a> {
    tests: &'a TestCode,
    imports: &'a [UseImport],
    module_path: Vec<String>,
    local_imports: Vec<Vec<UseImport>>,
    bindings: LocalValues,
    calls: Vec<ServeCall>,
}

impl ServeCalls<'_> {
    fn imported(&self, name: &str) -> bool {
        if self.bindings.shadows(name) {
            return false;
        }
        self.local_imports
            .iter()
            .rev()
            .flatten()
            .chain(
                self.imports
                    .iter()
                    .filter(|item| item.module_path == self.module_path),
            )
            .find(|item| !item.test_only && !item.type_only && item.alias == name)
            .is_some_and(is_serve_import)
    }

    fn inspect(&mut self, expr: &Expr) -> Option<usize> {
        if self.tests.contains(expr.span()) || is_test_only_expr(expr) {
            return None;
        }
        match ungrouped_expression(expr) {
            Expr::Call(call) => {
                visit::visit_expr_call(self, call);
                if !is_serve_call(call, |name| self.imported(name)) {
                    return None;
                }
                let index = self.calls.len();
                self.calls.push(ServeCall {
                    span: call_span(call),
                    graceful_shutdown: false,
                    awaited_without_shutdown: false,
                });
                Some(index)
            }
            Expr::MethodCall(call) => {
                let receiver = self.inspect(&call.receiver);
                for arg in production_args(&call.args, self.tests) {
                    self.visit_expr(arg);
                }
                let index = receiver?;
                if call.method == "with_graceful_shutdown" {
                    self.calls[index].graceful_shutdown = true;
                    return None;
                }
                (call.method == "tcp_nodelay").then_some(index)
            }
            Expr::Await(awaited) => {
                if let Some(index) = self.inspect(&awaited.base) {
                    self.calls[index].awaited_without_shutdown = true;
                }
                None
            }
            Expr::Path(_) => self.bindings.get(expr),
            expr => {
                visit::visit_expr(self, expr);
                None
            }
        }
    }
}

impl<'ast> Visit<'ast> for ServeCalls<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.inspect(expr);
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if !self.tests.contains(item.span()) {
            let enclosing_imports = std::mem::take(&mut self.local_imports);
            let enclosing_bindings = std::mem::take(&mut self.bindings);
            visit::visit_item(self, item);
            self.bindings = enclosing_bindings;
            self.local_imports = enclosing_imports;
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        self.module_path.push(module.ident.to_string());
        visit::visit_item_mod(self, module);
        self.module_path.pop();
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = self.bindings.clone();
        let imports = block
            .stmts
            .iter()
            .filter_map(|stmt| match stmt {
                Stmt::Item(Item::Use(item)) if !self.tests.contains(item.span()) => Some(item),
                _ => None,
            })
            .flat_map(|item| imports_of(item, &[], false, SourceSpan::new("", 1, 1)))
            .collect();
        self.local_imports.push(imports);
        visit::visit_block(self, block);
        self.local_imports.pop();
        self.bindings = outer;
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if self.tests.contains(local.span()) {
            return;
        }
        let value = local
            .init
            .as_ref()
            .and_then(|init| self.inspect(&init.expr));
        if let Some((_, otherwise)) = local.init.as_ref().and_then(|init| init.diverge.as_ref()) {
            self.visit_expr(otherwise);
        }
        self.bindings.bind(&local.pat, value);
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        let value = self.inspect(&assign.right);
        if !self.bindings.assign(&assign.left, value) {
            self.visit_expr(&assign.left);
        }
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if !self.tests.contains(invocation.path.span()) {
            visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
        }
    }
}

pub(super) fn is_serve_import(import: &UseImport) -> bool {
    import.target == ["axum", "serve"] || import.target == ["axum", "serve", "serve"]
}

pub(super) fn is_serve_call(call: &ExprCall, imported: impl FnOnce(&str) -> bool) -> bool {
    let Expr::Path(function) = ungrouped_expression(&call.func) else {
        return false;
    };
    if function.qself.is_some() {
        return false;
    }
    let mut segments = function.path.segments.iter().map(|segment| &segment.ident);
    match (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) {
        (Some(name), None, None, None) => {
            function.path.leading_colon.is_none() && imported(&name.to_string())
        }
        (Some(root), Some(module), function, None) => {
            root == "axum" && module == "serve" && function.is_none_or(|name| name == "serve")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::names_serve;

    #[test]
    fn only_the_whole_word_names_serve() {
        for text in [
            "serve",
            "axum::serve(l, app)",
            "{serve}",
            "é serve;",
            "use a::serve as s;",
        ] {
            assert!(names_serve(text), "{text}");
        }
        for text in [
            "server",
            "observe",
            "serve_dir",
            "reserve serves",
            "éserve",
            "",
        ] {
            assert!(!names_serve(text), "{text}");
        }
    }
}
