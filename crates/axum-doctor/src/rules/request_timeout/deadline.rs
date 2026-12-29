use syn::visit::Visit;
use syn::{
    Expr, ExprAsync, ExprAwait, ExprCall, ExprClosure, ExprMethodCall, ExprPath, FnArg, Ident,
    Local, Macro, Pat,
};

use super::functions::{Function, FunctionIndex};
use super::known_calls::{describe, identifiers, is_type_name};
use super::value::Coverage;

const MAX_FOLLOWED_HELPERS: usize = 32;

pub(super) fn function_coverage(index: &FunctionIndex<'_>, id: usize) -> Coverage {
    let function = &index.functions[id];
    let next = function.signature.inputs.len().saturating_sub(1);
    let mut visitor = DeadlineVisitor::new(index, function, Vec::new());
    visitor.follow(id, &[next]);
    visitor.coverage
}

pub(super) fn closure_coverage(
    index: &FunctionIndex<'_>,
    caller: &Function<'_>,
    closure: &ExprClosure,
) -> Coverage {
    let next = closure.inputs.last().and_then(binding);
    let mut visitor = DeadlineVisitor::new(index, caller, next.into_iter().collect());
    visitor.visit_expr(&closure.body);
    visitor.coverage
}

struct DeadlineVisitor<'p> {
    index: &'p FunctionIndex<'p>,
    function: &'p Function<'p>,
    request: Vec<Ident>,
    followed: Vec<usize>,
    coverage: Coverage,
}

impl<'p> DeadlineVisitor<'p> {
    const fn new(
        index: &'p FunctionIndex<'p>,
        function: &'p Function<'p>,
        request: Vec<Ident>,
    ) -> Self {
        Self {
            index,
            function,
            request,
            followed: Vec::new(),
            coverage: Coverage::Missing,
        }
    }

    fn raise(&mut self, coverage: Coverage) {
        if self.coverage < coverage {
            self.coverage = coverage;
        }
    }

    fn follow(&mut self, id: usize, positions: &[usize]) {
        if self.followed.contains(&id) {
            return;
        }
        if self.followed.len() == MAX_FOLLOWED_HELPERS {
            let name = &self.index.functions[id].signature.ident;
            self.raise(Coverage::Unresolved(format!("`{name}`")));
            return;
        }
        self.followed.push(id);
        let index = self.index;
        let function = &index.functions[id];
        let inputs = &function.signature.inputs;
        let request = positions
            .iter()
            .filter_map(|position| match inputs.get(*position)? {
                FnArg::Typed(input) => binding(&input.pat),
                FnArg::Receiver(_) => None,
            })
            .collect();
        let caller = std::mem::replace(&mut self.function, function);
        let outer = std::mem::replace(&mut self.request, request);
        self.visit_block(function.block);
        self.function = caller;
        self.request = outer;
    }

    fn runs_request(&self, expr: &Expr) -> bool {
        let mut pending = PendingRequest {
            names: &self.request,
            in_async_block: false,
            found: false,
        };
        pending.visit_expr(expr);
        pending.found
    }
}

impl<'ast> Visit<'ast> for DeadlineVisitor<'_> {
    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init {
            if self.runs_request(&init.expr) {
                self.request.extend(binding(&local.pat));
            }
        }
        syn::visit::visit_local(self, local);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let positions = (0..call.args.len())
            .filter(|position| self.runs_request(&call.args[*position]))
            .collect::<Vec<_>>();
        if let (Expr::Path(callee), [.., last]) = (call.func.as_ref(), positions.as_slice()) {
            if let Some(id) = self.index.resolve(self.function, &callee.path) {
                self.follow(id, &positions);
            } else {
                let path = self.index.canonical_path(self.function, &callee.path);
                self.raise(external_coverage(&path, *last));
            }
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "timeout" && self.runs_request(&call.receiver) {
            self.raise(Coverage::Covered);
        }
        let hands_over = call
            .args
            .iter()
            .any(|arg| !matches!(arg, Expr::Closure(_)) && self.runs_request(arg));
        if hands_over && call.method != "scope" {
            let method = &call.method;
            self.raise(Coverage::Unresolved(match describe(&call.receiver) {
                Some(receiver) => format!("`{receiver}.{method}(..)`"),
                None => format!("`.{method}(..)`"),
            }));
        }
        syn::visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, item: &'ast Macro) {
        let names = identifiers(item.tokens.clone());
        let runs_request = names
            .iter()
            .any(|name| self.request.iter().any(|request| request == name));
        let has_deadline = names
            .iter()
            .any(|name| name.contains("sleep") || name.contains("timeout"));
        if runs_request && has_deadline {
            self.raise(Coverage::Unresolved(
                "a deadline inside a middleware macro".to_owned(),
            ));
        }
    }
}

fn external_coverage(path: &[String], request_position: usize) -> Coverage {
    let name = path.last().map(String::as_str).unwrap_or_default();
    if matches!(name, "timeout" | "timeout_at") && request_position > 0 {
        return Coverage::Covered;
    }
    let has_no_deadline = match path {
        [name] => is_type_name(name),
        [root, ..] => matches!(
            root.as_str(),
            "std" | "core" | "tokio" | "futures" | "futures_util" | "axum" | "Box" | "Pin" | "Next"
        ),
        [] => false,
    };
    if has_no_deadline {
        Coverage::Missing
    } else {
        Coverage::Unresolved(format!("`{}`", path.join("::")))
    }
}

struct PendingRequest<'a> {
    names: &'a [Ident],
    in_async_block: bool,
    found: bool,
}

impl<'ast> Visit<'ast> for PendingRequest<'_> {
    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        self.found |= self.names.iter().any(|name| path.path.is_ident(name));
    }

    fn visit_expr_async(&mut self, block: &'ast ExprAsync) {
        let outer = std::mem::replace(&mut self.in_async_block, true);
        syn::visit::visit_expr_async(self, block);
        self.in_async_block = outer;
    }

    fn visit_expr_await(&mut self, expr: &'ast ExprAwait) {
        if self.in_async_block {
            syn::visit::visit_expr_await(self, expr);
        }
    }
}

fn binding(pat: &Pat) -> Option<Ident> {
    match pat {
        Pat::Ident(pat) => Some(pat.ident.clone()),
        Pat::Type(pat) => binding(&pat.pat),
        _ => None,
    }
}
