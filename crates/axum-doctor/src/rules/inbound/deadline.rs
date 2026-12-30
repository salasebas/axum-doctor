use syn::visit::Visit;
use syn::{Expr, ExprAsync, ExprAwait, ExprCall, ExprClosure, ExprPath, FnArg, Ident, Macro, Pat};

use crate::identifiers::identifiers;

use super::functions::{Function, FunctionIndex};
use super::production_code::visit_production_code;
use super::value::Coverage;

pub(super) fn function_coverage(index: &FunctionIndex<'_>, id: usize) -> Coverage {
    let function = &index.functions[id];
    let next = match function.signature.inputs.last() {
        Some(FnArg::Typed(input)) => binding(&input.pat),
        _ => None,
    };
    let mut visitor = DeadlineVisitor::new(
        index,
        function,
        next,
        format!("`{}`", function.signature.ident),
    );
    visitor.visit_block(function.block);
    visitor.coverage
}

pub(super) fn closure_coverage(
    index: &FunctionIndex<'_>,
    caller: &Function<'_>,
    closure: &ExprClosure,
) -> Coverage {
    let mut visitor = DeadlineVisitor::new(
        index,
        caller,
        closure.inputs.last().and_then(binding),
        "a middleware closure".to_owned(),
    );
    match closure.body.as_ref() {
        Expr::Async(body) => visitor.visit_block(&body.block),
        body => visitor.visit_expr(body),
    }
    visitor.coverage
}

struct DeadlineVisitor<'p> {
    index: &'p FunctionIndex<'p>,
    function: &'p Function<'p>,
    next: Option<&'p Ident>,
    in_future: bool,
    name: String,
    coverage: Coverage,
}

impl<'p> DeadlineVisitor<'p> {
    const fn new(
        index: &'p FunctionIndex<'p>,
        function: &'p Function<'p>,
        next: Option<&'p Ident>,
        name: String,
    ) -> Self {
        Self {
            index,
            function,
            next,
            in_future: false,
            name,
            coverage: Coverage::Missing,
        }
    }

    fn is_timeout(&self, call: &ExprCall) -> bool {
        let Expr::Path(callee) = call.func.as_ref() else {
            return false;
        };
        let path = self.index.canonical_path(self.function, &callee.path);
        match path.as_slice() {
            [name] => is_timeout_name(name) && !self.index.defines(name),
            [root, .., name] => root == "tokio" && is_timeout_name(name),
            [] => false,
        }
    }

    fn receives_pending_next(&self, call: &ExprCall) -> bool {
        self.next.is_some_and(|next| {
            let mut pending = PendingNext {
                next,
                in_future: false,
                found: false,
            };
            for arg in call.args.iter().skip(1) {
                pending.visit_expr(arg);
            }
            pending.found
        })
    }

    fn inside_future(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.in_future, true);
        visit(self);
        self.in_future = outer;
    }
}

impl<'ast> Visit<'ast> for DeadlineVisitor<'_> {
    visit_production_code!('ast);

    fn visit_expr_await(&mut self, expr: &'ast ExprAwait) {
        if self.in_future || !self.next.is_some_and(|next| runs_next(&expr.base, next)) {
            syn::visit::visit_expr_await(self, expr);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if self.is_timeout(call) && self.receives_pending_next(call) {
            self.coverage = Coverage::Covered;
        } else {
            syn::visit::visit_expr_call(self, call);
        }
    }

    fn visit_expr_async(&mut self, block: &'ast ExprAsync) {
        self.inside_future(|visitor| syn::visit::visit_expr_async(visitor, block));
    }

    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        self.inside_future(|visitor| syn::visit::visit_expr_closure(visitor, closure));
    }

    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        if self.next.is_some_and(|next| path.path.is_ident(next)) {
            self.raise_unresolved();
        }
    }

    fn visit_macro(&mut self, item: &'ast Macro) {
        let names = identifiers(item.tokens.clone());
        if self
            .next
            .is_some_and(|next| names.iter().any(|name| next == name))
        {
            self.raise_unresolved();
        }
    }
}

impl DeadlineVisitor<'_> {
    fn raise_unresolved(&mut self) {
        if self.coverage == Coverage::Missing {
            self.coverage = Coverage::Unresolved(self.name.clone());
        }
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

fn is_timeout_name(name: &str) -> bool {
    matches!(name, "timeout" | "timeout_at")
}

fn runs_next(expr: &Expr, next: &Ident) -> bool {
    match expr {
        Expr::MethodCall(call) if call.method == "run" => {
            matches!(call.receiver.as_ref(), Expr::Path(path) if path.path.is_ident(next))
        }
        Expr::MethodCall(call) => call.method != "timeout" && runs_next(&call.receiver, next),
        _ => false,
    }
}

fn binding(pat: &Pat) -> Option<&Ident> {
    match pat {
        Pat::Ident(pat) => Some(&pat.ident),
        Pat::Type(pat) => binding(&pat.pat),
        _ => None,
    }
}
