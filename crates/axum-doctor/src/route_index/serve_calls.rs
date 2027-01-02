use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, Item, ItemMod, Local, Stmt};
use web_doctor_core::rust_rules::{is_test_only_expr, visit_macro_arguments, TestCode};
use web_doctor_core::SourceSpan;
use web_doctor_engine::model::{SourceFile, UseImport};
use web_doctor_engine::source_index::{call_span, imports_of, ungrouped_expression, LocalValues};

/// Finds where the production calls of `axum::serve` start.
pub(crate) fn serve_calls(file: &SourceFile) -> Vec<LineColumn> {
    file.parsed().map_or_else(Vec::new, |syntax| {
        find(
            syntax,
            &file.text,
            &file.module_path,
            &file.uses,
            &file.test_code,
        )
    })
}

fn find(
    syntax: &syn::File,
    text: &str,
    module_path: &[String],
    imports: &[UseImport],
    tests: &TestCode,
) -> Vec<LineColumn> {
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
fn names_serve(text: &str) -> bool {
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
    bindings: LocalValues<()>,
    calls: Vec<LineColumn>,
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
}

impl<'ast> Visit<'ast> for ServeCalls<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if !self.tests.contains_node(expr) && !is_test_only_expr(expr) {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        visit::visit_expr_call(self, call);
        if is_serve_call(call, |name| self.imported(name)) {
            self.calls.push(call_span(call).start());
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if !self.tests.contains_node(item) {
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
                Stmt::Item(Item::Use(item)) if !self.tests.contains_node(item) => Some(item),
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
        if !self.tests.contains_node(local) {
            visit::visit_local(self, local);
            self.bindings.bind(&local.pat, None);
        }
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if !self.tests.contains(invocation.path.span()) {
            visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
        }
    }
}

fn is_serve_import(import: &UseImport) -> bool {
    import.target == ["axum", "serve"] || import.target == ["axum", "serve", "serve"]
}

fn is_serve_call(call: &ExprCall, imported: impl FnOnce(&str) -> bool) -> bool {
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
    use syn::Item;
    use web_doctor_core::rust_rules::TestCode;

    use web_doctor_core::SourceSpan;

    use super::{find, imports_of, names_serve};

    fn serve_lines(source: &str) -> syn::Result<Vec<usize>> {
        let syntax = syn::parse_str::<syn::File>(source)?;
        let imports = syntax
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Use(item) => Some(imports_of(item, &[], false, SourceSpan::new("", 1, 1))),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        let calls = find(&syntax, source, &[], &imports, &TestCode::find(&syntax));
        Ok(calls.iter().map(|start| start.line).collect())
    }

    #[test]
    fn servers_in_text_tests_and_other_crates_are_ignored() -> syn::Result<()> {
        let source = r#"use axum::serve as run_server;
async fn run() {
    // axum::serve(listener, app);
    let sample = "axum::serve(listener, app);";
    (axum::serve(listener, app)).with_graceful_shutdown(signal()).await;
    run_server(listener, app).await;
    other::serve(listener, app).await;
    stringify!(axum::serve(listener, app));
    #[cfg(test)]
    axum::serve(listener, app).await;
}
#[cfg(test)]
async fn test_run() {
    axum::serve(listener, app).await;
}
"#;
        assert_eq!(serve_lines(source)?, [5, 6]);
        Ok(())
    }

    #[test]
    fn servers_follow_local_imports_macros_and_shadowing() -> syn::Result<()> {
        let source = r#"async fn run() {
    use axum::serve as start;
    start(l, app).tcp_nodelay(true).await;
    tokio::select! { _ = axum::serve::serve(l, app) => {} }
    tokio::try_join!(start(l, app), start(m, app));
    {
        let start = || {};
        { start(); }
    }
    start(l, app).await;
}
"#;
        assert_eq!(serve_lines(source)?, [3, 4, 5, 5, 10]);
        Ok(())
    }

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
