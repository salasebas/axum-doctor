use syn::visit::Visit;
use syn::{Expr, ExprAsync, ExprAwait, ExprCall, ExprPath, FnArg, Ident, Pat};
use web_doctor_engine::functions::{Function, FunctionIndex};
use web_doctor_engine::visit_production_code;

pub(super) fn function_has_deadline(index: &FunctionIndex<'_>, id: usize) -> bool {
    let function = &index.functions[id];
    let next = match function.signature.inputs.last() {
        Some(FnArg::Typed(input)) => binding(&input.pat),
        _ => None,
    };
    next.is_some_and(|next| {
        let mut visitor = Deadline::new(index, function, next);
        visitor.visit_block(function.block);
        visitor.found
    })
}

pub(super) fn closure_has_deadline(
    index: &FunctionIndex<'_>,
    caller: &Function<'_>,
    closure: &syn::ExprClosure,
) -> bool {
    closure.inputs.last().and_then(binding).is_some_and(|next| {
        let mut visitor = Deadline::new(index, caller, next);
        visitor.visit_expr(&closure.body);
        visitor.found
    })
}

struct Deadline<'p> {
    index: &'p FunctionIndex<'p>,
    function: &'p Function<'p>,
    next: &'p Ident,
    found: bool,
}

impl<'p> Deadline<'p> {
    const fn new(
        index: &'p FunctionIndex<'p>,
        function: &'p Function<'p>,
        next: &'p Ident,
    ) -> Self {
        Self {
            index,
            function,
            next,
            found: false,
        }
    }

    fn is_timeout(&self, call: &ExprCall) -> bool {
        let Expr::Path(callee) = call.func.as_ref() else {
            return false;
        };
        let path = self.index.canonical_path(self.function, &callee.path);
        let Some((name, owner)) = path.split_last() else {
            return false;
        };
        matches!(name.as_str(), "timeout" | "timeout_at")
            && match owner.first() {
                Some(root) => root == "tokio",
                None => self.index.resolve(self.function, &callee.path).is_none(),
            }
    }

    fn receives_pending_next(&self, call: &ExprCall) -> bool {
        let mut pending = PendingNext {
            next: self.next,
            in_future: false,
            found: false,
        };
        for arg in call.args.iter().skip(1) {
            pending.visit_expr(arg);
        }
        pending.found
    }
}

impl<'ast> Visit<'ast> for Deadline<'_> {
    visit_production_code!('ast);

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.found |= self.is_timeout(call) && self.receives_pending_next(call);
        syn::visit::visit_expr_call(self, call);
    }
}

struct PendingNext<'a> {
    next: &'a Ident,
    in_future: bool,
    found: bool,
}

impl<'ast> Visit<'ast> for PendingNext<'_> {
    visit_production_code!('ast);

    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        self.found |= path.path.is_ident(self.next);
    }

    fn visit_expr_await(&mut self, expr: &'ast ExprAwait) {
        if self.in_future {
            syn::visit::visit_expr_await(self, expr);
        }
    }

    fn visit_expr_async(&mut self, block: &'ast ExprAsync) {
        let outer = std::mem::replace(&mut self.in_future, true);
        syn::visit::visit_expr_async(self, block);
        self.in_future = outer;
    }
}

fn binding(pat: &Pat) -> Option<&Ident> {
    match pat {
        Pat::Ident(pat) => Some(&pat.ident),
        Pat::Type(pat) => binding(&pat.pat),
        _ => None,
    }
}
