use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, Macro};

use crate::source_index::ungrouped_expression;

/// Returns whether the macro never returns to the code after it.
pub(super) fn macro_diverges(call: &Macro) -> bool {
    macro_name_is(
        call,
        &["bail", "panic", "todo", "unimplemented", "unreachable"],
    )
}

/// Returns whether the macro can leave the function.
pub(super) fn macro_may_leave(call: &Macro) -> bool {
    macro_diverges(call) || macro_name_is(call, &["assert", "assert_eq", "assert_ne", "ensure"])
}

fn macro_name_is(call: &Macro, names: &[&str]) -> bool {
    let name = call.path.segments.last();
    name.is_some_and(|name| names.iter().any(|expected| name.ident == expected))
}

/// Returns whether the call ends the process.
pub(super) fn ends_process(call: &ExprCall) -> bool {
    let Expr::Path(path) = ungrouped_expression(&call.func) else {
        return false;
    };
    let mut names = path.path.segments.iter().rev().map(|name| &name.ident);
    names
        .next()
        .is_some_and(|name| name == "exit" || name == "abort")
        && names.next().is_none_or(|owner| owner == "process")
}

/// Returns whether the visited code can skip the code after it.
pub(super) fn may_leave(visit: impl FnOnce(&mut Exits)) -> bool {
    let mut exits = Exits { found: false };
    visit(&mut exits);
    exits.found
}

pub(super) struct Exits {
    found: bool,
}

impl<'ast> Visit<'ast> for Exits {
    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}

    fn visit_expr_return(&mut self, _: &'ast syn::ExprReturn) {
        self.found = true;
    }

    fn visit_expr_break(&mut self, _: &'ast syn::ExprBreak) {
        self.found = true;
    }

    fn visit_expr_continue(&mut self, _: &'ast syn::ExprContinue) {
        self.found = true;
    }

    fn visit_expr_try(&mut self, _: &'ast syn::ExprTry) {
        self.found = true;
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.found |= ends_process(call);
        visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, call: &'ast Macro) {
        self.found |= macro_may_leave(call);
    }
}
