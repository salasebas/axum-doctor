use std::collections::BTreeMap;
use std::fs;

use syn::visit::{self, Visit};
use syn::{Expr, ExprAwait, ExprCall, ExprMethodCall, Item, ItemFn, ItemUse};
use web_doctor_core::rust_rules::is_test_only;
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::FunctionIndex;
use web_doctor_engine::model::{PackageInfo, UseImport, WorkspaceInfo};
use web_doctor_engine::resolution::{last_segment, segments};
use web_doctor_engine::source_index::imports_of;
use web_doctor_engine::visit_production_code;

pub(super) struct OutsideBinary<'a> {
    pub(super) package: &'a PackageInfo,
    pub(super) path: &'a camino::Utf8Path,
    /// Functions of scanned libraries that the root file of the binary runs.
    pub(super) runs: Vec<usize>,
}

pub(super) fn outside_binaries<'a>(
    workspace: &'a WorkspaceInfo,
    index: &FunctionIndex<'_>,
) -> Vec<OutsideBinary<'a>> {
    workspace
        .packages
        .iter()
        .filter(|package| !workspace.selected_packages.contains(&package.name))
        .flat_map(|package| {
            let binaries = package.targets.iter().filter(|target| target.is_binary());
            binaries.map(move |target| (package, target.src_path.as_path()))
        })
        .filter_map(|(package, path)| {
            let text = fs::read_to_string(path).ok()?;
            #[expect(
                clippy::disallowed_methods,
                reason = "the source index holds no files of unselected packages"
            )]
            let syntax = syn::parse_file(&text).ok()?;
            let runs = reached_calls(&syntax)
                .iter()
                .filter_map(|call| call.exported_function(package, index))
                .collect();
            Some(OutsideBinary {
                package,
                path,
                runs,
            })
        })
        .collect()
}

/// Returns the calls that `main` and the functions it runs in the same file make.
fn reached_calls(file: &syn::File) -> Vec<Call> {
    let mut functions = BTreeMap::new();
    let mut imports = Calls::default();
    for item in &file.items {
        match item {
            Item::Fn(function) if !is_test_only(&function.attrs) => {
                functions.insert(function.sig.ident.to_string(), function);
            }
            Item::Use(item) if !is_test_only(&item.attrs) => imports.visit_item_use(item),
            _ => {}
        }
    }
    let mut pending = Vec::from_iter(functions.remove("main"));
    let mut reached = Vec::new();
    while let Some(function) = pending.pop() {
        let mut calls = Calls::default();
        calls.visit_block(&function.block);
        calls.imports.extend(imports.imports.iter().cloned());
        for mut call in calls.found {
            if let Some(import) = calls.imports.iter().find(|item| item.binds(&call.path)) {
                call.path = [&import.target, &call.path[1..]].concat();
            } else if let [name] = call.path.as_slice() {
                let runs = |function: &&ItemFn| call.polled || function.sig.asyncness.is_none();
                if functions.get(name).is_some_and(runs) {
                    pending.extend(functions.remove(name));
                }
            }
            reached.push(call);
        }
    }
    reached
}

#[derive(Default)]
struct Calls {
    imports: Vec<UseImport>,
    found: Vec<Call>,
}

struct Call {
    path: Vec<String>,
    polled: bool,
}

impl Call {
    fn exported_function(&self, package: &PackageInfo, index: &FunctionIndex<'_>) -> Option<usize> {
        let (library, name) = (self.path.first()?, self.path.last()?);
        let mut candidates = (0..index.functions.len()).filter(|id| {
            let function = &index.functions[*id];
            let owner = &function.file.package;
            function.exported
                && function.owner.is_none()
                && function.signature.ident == name
                && (self.polled || function.signature.asyncness.is_none())
                && owner.replace('-', "_") == *library
                && package.direct_dependencies.contains(owner)
        });
        candidates.next().filter(|_| candidates.next().is_none())
    }
}

impl Calls {
    fn record(&mut self, call: &ExprCall, polled: bool) {
        if let Expr::Path(function) = call.func.as_ref() {
            let path = segments(&function.path);
            self.found.push(Call { path, polled });
        }
    }

    fn polled(&mut self, expr: &Expr) {
        if let Expr::Call(call) = expr {
            self.record(call, true);
        }
    }
}

impl<'ast> Visit<'ast> for Calls {
    visit_production_code!('ast);

    fn visit_item(&mut self, item: &'ast Item) {
        if let Item::Use(item) = item {
            self.visit_item_use(item);
        }
    }

    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        self.imports
            .extend(imports_of(item, &[], false, SourceSpan::new("", 1, 1)));
    }

    fn visit_expr_await(&mut self, expr: &'ast ExprAwait) {
        self.polled(&expr.base);
        visit::visit_expr_await(self, expr);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method.to_string().starts_with("spawn") {
            return;
        }
        if call.method == "block_on" {
            for arg in &call.args {
                self.polled(arg);
            }
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if matches!(call.func.as_ref(), Expr::Path(function) if last_segment(&function.path).starts_with("spawn"))
        {
            return;
        }
        self.record(call, false);
        visit::visit_expr_call(self, call);
    }
}
