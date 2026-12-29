use syn::visit::Visit;
use syn::{Expr, ExprAsync, ExprAwait, ExprCall, ExprClosure, ExprPath, FnArg, Ident, Macro, Pat};

use super::functions::{Function, FunctionIndex};
use super::known_calls::identifiers;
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

    fn mentions_next(&self, expr: &Expr) -> bool {
        let mut inner = Self::new(self.index, self.function, self.next, String::new());
        inner.in_future = true;
        inner.visit_expr(expr);
        inner.coverage != Coverage::Missing
    }

    fn inside_future(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.in_future, true);
        visit(self);
        self.in_future = outer;
    }
}

impl<'ast> Visit<'ast> for DeadlineVisitor<'_> {
    fn visit_expr_await(&mut self, expr: &'ast ExprAwait) {
        if self.in_future || !self.next.is_some_and(|next| runs_next(&expr.base, next)) {
            syn::visit::visit_expr_await(self, expr);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let is_timeout = matches!(call.func.as_ref(), Expr::Path(function)
            if self.index.canonical_path(self.function, &function.path).last()
                .is_some_and(|name| name == "timeout" || name == "timeout_at"));
        if is_timeout && call.args.iter().skip(1).any(|arg| self.mentions_next(arg)) {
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
