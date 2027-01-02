use std::collections::BTreeSet;

use camino::Utf8Path;
use proc_macro2::LineColumn;
use syn::visit::Visit;
use syn::{Expr, ExprAwait, ExprCall};

use super::functions::{Function, FunctionIndex};
use super::production_code::visit_production_code;
use crate::source_index::call_span;

/// Positions of awaited function calls that wait for an HTTP response.
pub(in crate::rules) struct RemoteCalls<'p>(BTreeSet<(&'p Utf8Path, LineColumn)>);

impl<'p> RemoteCalls<'p> {
    pub(in crate::rules) fn find(index: &FunctionIndex<'p>) -> Self {
        let mut remote = BTreeSet::new();
        let mut callers = Vec::new();
        for (id, function) in index.functions.iter().enumerate() {
            let mut waits = Waits {
                index,
                caller: function,
                sends: false,
                calls: Vec::new(),
            };
            waits.visit_block(function.block);
            if waits.sends {
                remote.insert(id);
            }
            callers.push(waits.calls);
        }
        loop {
            let known = remote.len();
            for (id, calls) in callers.iter().enumerate() {
                if calls.iter().any(|(callee, _)| remote.contains(callee)) {
                    remote.insert(id);
                }
            }
            if remote.len() == known {
                break;
            }
        }
        Self(
            index
                .functions
                .iter()
                .zip(&callers)
                .flat_map(|(caller, calls)| {
                    calls
                        .iter()
                        .filter(|(callee, _)| remote.contains(callee))
                        .map(|(_, position)| (caller.file.relative_path.as_path(), *position))
                })
                .collect(),
        )
    }

    pub(in crate::rules) fn contains(&self, path: &Utf8Path, call: &ExprCall) -> bool {
        self.0.contains(&(path, call_span(call).start()))
    }
}

struct Waits<'a, 'p> {
    index: &'a FunctionIndex<'p>,
    caller: &'a Function<'p>,
    sends: bool,
    calls: Vec<(usize, LineColumn)>,
}

impl<'ast> Visit<'ast> for Waits<'_, '_> {
    visit_production_code!('ast);

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}

    fn visit_expr_await(&mut self, node: &'ast ExprAwait) {
        match node.base.as_ref() {
            Expr::MethodCall(call) => self.sends |= call.method == "send" && call.args.is_empty(),
            Expr::Call(call) => {
                if let Expr::Path(path) = call.func.as_ref() {
                    let callee = self.index.resolve(self.caller, &path.path);
                    if let Some(callee) = callee.filter(|_| !records_audit(&path.path)) {
                        self.calls.push((callee, call_span(call).start()));
                    }
                }
            }
            _ => {}
        }
        syn::visit::visit_expr_await(self, node);
    }
}

fn records_audit(path: &syn::Path) -> bool {
    path.segments.iter().any(|segment| {
        segment
            .ident
            .to_string()
            .split('_')
            .any(|word| word == "audit")
    })
}
