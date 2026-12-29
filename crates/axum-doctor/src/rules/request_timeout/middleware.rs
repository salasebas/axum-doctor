use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Block, Expr, ExprCall, ExprPath, FnArg, Ident, Local, Macro, Pat, Token};

use super::value::Coverage;

pub(super) fn function_coverage(inputs: &Punctuated<FnArg, Token![,]>, block: &Block) -> Coverage {
    let Some(FnArg::Typed(next)) = inputs.last() else {
        return Coverage::Missing;
    };
    let mut visitor = DeadlineVisitor::new(&next.pat);
    visitor.visit_block(block);
    visitor.coverage
}

pub(super) fn closure_coverage(closure: &syn::ExprClosure) -> Coverage {
    let Some(next) = closure.inputs.last() else {
        return Coverage::Missing;
    };
    let mut visitor = DeadlineVisitor::new(next);
    visitor.visit_expr(&closure.body);
    visitor.coverage
}

struct DeadlineVisitor {
    request: Vec<Ident>,
    coverage: Coverage,
}

impl DeadlineVisitor {
    fn new(next: &Pat) -> Self {
        Self {
            request: binding(next).into_iter().collect(),
            coverage: Coverage::Missing,
        }
    }

    fn runs_request(&self, expr: &Expr) -> bool {
        let mut mentions = Mentions {
            names: &self.request,
            found: false,
        };
        mentions.visit_expr(expr);
        mentions.found
    }
}

impl<'ast> Visit<'ast> for DeadlineVisitor {
    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init {
            if !is_awaited(&init.expr) && self.runs_request(&init.expr) {
                self.request.extend(binding(&local.pat));
            }
        }
        syn::visit::visit_local(self, local);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let is_timeout = matches!(call.func.as_ref(), Expr::Path(path)
        if path.path.segments.last().is_some_and(|segment| {
            segment.ident == "timeout" || segment.ident == "timeout_at"
        }));
        if is_timeout && call.args.iter().skip(1).any(|arg| self.runs_request(arg)) {
            self.coverage = Coverage::Covered;
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, item: &'ast Macro) {
        let tokens = item.tokens.to_string();
        if tokens.contains("sleep") || tokens.contains("timeout") {
            let reason = Coverage::Unresolved("a deadline inside a middleware macro".to_owned());
            self.coverage = self.coverage.clone().max(reason);
        }
    }
}

struct Mentions<'a> {
    names: &'a [Ident],
    found: bool,
}

impl<'ast> Visit<'ast> for Mentions<'_> {
    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        self.found |= self.names.iter().any(|name| path.path.is_ident(name));
    }
}

fn binding(pat: &Pat) -> Option<Ident> {
    match pat {
        Pat::Ident(pat) => Some(pat.ident.clone()),
        Pat::Type(pat) => binding(&pat.pat),
        _ => None,
    }
}

fn is_awaited(expr: &Expr) -> bool {
    match expr {
        Expr::Await(_) => true,
        Expr::Try(expr) => is_awaited(&expr.expr),
        Expr::Paren(expr) => is_awaited(&expr.expr),
        _ => false,
    }
}
