use std::rc::Rc;

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, Item, Local, Stmt};
use web_doctor_core::rust_rules::visit_macro_arguments;

use crate::model::SourceFile;
use crate::source_index::{call_span, production_args};

use super::model::{BlockScope, Scope};

pub(super) struct ServedRouter {
    pub(super) router: Expr,
    pub(super) scope: Scope,
}

pub(super) fn served_routers(
    statement: &Stmt,
    file: &SourceFile,
    scope: &Scope,
) -> Vec<ServedRouter> {
    if file.serve_calls.is_empty() {
        return Vec::new();
    }
    let mut served = ServedRouters {
        file,
        scope: scope.clone(),
        routers: Vec::new(),
    };
    served.visit_stmt(statement);
    served.routers
}

struct ServedRouters<'a> {
    file: &'a SourceFile,
    scope: Scope,
    routers: Vec<ServedRouter>,
}

impl ServedRouters<'_> {
    fn in_scope(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = self.scope.clone();
        self.scope.blocks.push(Rc::new(BlockScope::default()));
        visit(self);
        self.scope = outer;
    }
}

impl<'ast> Visit<'ast> for ServedRouters<'_> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = self.scope.clone();
        self.scope.add_bindings(self.file, block);
        visit::visit_block(self, block);
        self.scope = outer;
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if self.file.test_code.contains(local.span()) {
            return;
        }
        if let Some(init) = &local.init {
            self.visit_local_init(init);
        }
        self.scope.bind_pattern(&local.pat);
    }

    fn visit_pat(&mut self, pat: &'ast syn::Pat) {
        self.scope.bind_pattern(pat);
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.in_scope(|served| visit::visit_arm(served, arm));
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.in_scope(|served| visit::visit_expr_closure(served, closure));
    }

    fn visit_expr_for_loop(&mut self, repeat: &'ast syn::ExprForLoop) {
        self.in_scope(|served| visit::visit_expr_for_loop(served, repeat));
    }

    fn visit_expr_if(&mut self, branch: &'ast syn::ExprIf) {
        self.in_scope(|served| {
            served.visit_expr(&branch.cond);
            served.visit_block(&branch.then_branch);
        });
        if let Some((_, otherwise)) = &branch.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_while(&mut self, repeat: &'ast syn::ExprWhile) {
        self.in_scope(|served| visit::visit_expr_while(served, repeat));
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let start = call_span(call).start();
        if self
            .file
            .serve_calls
            .iter()
            .any(|serve| serve.span.start() == start)
        {
            if let Some(router) = production_args(&call.args, &self.file.test_code).nth(1) {
                self.routers.push(ServedRouter {
                    router: router.clone(),
                    scope: self.scope.clone(),
                });
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
    }
}
