use std::collections::BTreeMap;
use std::rc::Rc;

use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, ExprMethodCall, Item, Local, Pat, Stmt};
use web_doctor_core::rust_rules::{is_test_only, is_test_only_expr, visit_macro_arguments};

use crate::source_index::{call_span, production_args};

use super::bindings::{bindings_used_by, BindingFlow};
use super::extract::{method_chain, ok_argument, FunctionRouteAnalyzer};
use super::model::{BlockScope, RouterSummary};
use super::paths::expr_path_ident;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BlockRole {
    FunctionBody,
    RouterValue,
    MountedRouter,
    Nested,
}

pub(super) struct RouterBinding {
    pub(super) summary: RouterSummary,
    pub(super) flow: BindingFlow,
}

pub(super) struct RouterBlock {
    pub(super) role: BlockRole,
    pub(super) routers: BTreeMap<String, RouterBinding>,
    pub(super) value: Option<RouterSummary>,
    scope_depth: usize,
    end: LineColumn,
}

impl FunctionRouteAnalyzer<'_, '_> {
    pub(super) fn analyze_block(
        &mut self,
        block: &Block,
        role: BlockRole,
    ) -> Option<RouterSummary> {
        let end = block.brace_token.span.close().end();
        let outer_end = std::mem::replace(&mut self.scope_end, end);
        self.blocks.push(RouterBlock {
            role,
            routers: BTreeMap::new(),
            value: None,
            scope_depth: self.scope.blocks.len(),
            end,
        });
        for statement in &block.stmts {
            if !self.file.test_code.contains_node(statement) && !is_test_statement(statement) {
                self.analyze_statement(statement);
            }
        }
        self.push_unforwarded_routers();
        self.scope_end = outer_end;
        let mut value = self.blocks.pop()?.value?;
        if value
            .plain_clone_of
            .as_ref()
            .is_some_and(|source| source.block == self.blocks.len())
        {
            value.plain_clone_of = None;
        }
        Some(value)
    }

    pub(super) fn analyze_nested_block(
        &mut self,
        block: &Block,
        role: BlockRole,
    ) -> Option<RouterSummary> {
        let start = block.brace_token.span.open();
        if self.file.test_code.contains(start) || !self.analyzed_blocks.insert(start.start()) {
            return None;
        }
        self.scope.add_bindings(self.file, block);
        let value = self.analyze_block(block, role);
        self.scope.blocks.pop();
        value
    }

    fn push_unforwarded_routers(&mut self) {
        let depth = self.blocks.len() - 1;
        while let Some(name) = self.blocks[depth]
            .routers
            .iter()
            .find_map(|(name, router)| {
                let unused = router.summary.plain_clone_of.is_some()
                    && router.flow.is_unused(self.uses_of(name, depth));
                unused.then(|| name.clone())
            })
        {
            let clone = self.blocks[depth].routers.remove(&name);
            if let Some(source) = clone.and_then(|clone| clone.summary.plain_clone_of) {
                if let Some(original) = self.blocks[source.block].routers.get_mut(&source.binding) {
                    original.flow.discard_clone(source.cloned_at);
                }
            }
        }
        for (name, router) in std::mem::take(&mut self.blocks[depth].routers) {
            if !router.flow.only_forwarded(self.uses_of(&name, depth)) {
                self.push_candidate_root(router.summary);
            }
        }
    }

    fn uses_of(&self, name: &str, depth: usize) -> impl Iterator<Item = LineColumn> + '_ {
        let end = self.blocks[depth].end;
        self.uses
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(move |position| *position < end)
    }

    pub(super) fn visible_router(&self, name: &str) -> Option<usize> {
        self.router_block(name, self.blocks.len())
    }

    fn router_block(&self, name: &str, blocks: usize) -> Option<usize> {
        let depth = self.blocks[..blocks]
            .iter()
            .rposition(|block| block.routers.contains_key(name))?;
        let hidden = self.scope.blocks[self.blocks[depth].scope_depth..]
            .iter()
            .any(|scope| scope.binds_value(name));
        (!hidden).then_some(depth)
    }

    pub(super) fn bind_pattern(&mut self, pat: &Pat, visible_from: LineColumn) {
        let mut names = BlockScope::default();
        names.visit_pat(pat);
        let current = self.blocks.len() - 1;
        let in_block_scope = self.scope.blocks.len() == self.blocks[current].scope_depth;
        let outer_blocks = if in_block_scope { current } else { current + 1 };
        for name in names.variables.keys() {
            if let Some(depth) = self.router_block(name, outer_blocks) {
                if let Some(router) = self.blocks[depth].routers.get_mut(name) {
                    router.flow.hide(pat.span().start()..pat.span().end());
                    router.flow.hide(visible_from..self.scope_end);
                }
            }
        }
        self.scope.bind_pattern(pat);
    }

    pub(super) fn follow_escaping_router(&mut self, expr: &Expr) -> bool {
        let current = self.blocks.len() - 1;
        let is_mounted = self.blocks[current].role == BlockRole::MountedRouter;
        let inner = ok_argument(expr, self.file).unwrap_or(expr);
        let follows = self.extends_or_mounts_local_router(inner, current)
            || (is_mounted && self.uses_only_nested_routers(inner));
        if !follows {
            return false;
        }
        let Some(summary) = self.router_from_expr(inner) else {
            return false;
        };
        if !is_mounted {
            self.push_candidate_root(summary);
        }
        true
    }

    fn extends_or_mounts_local_router(&self, expr: &Expr, current: usize) -> bool {
        let extends_outer_router = expr_path_ident(method_chain(expr).0)
            .and_then(|name| self.visible_router(&name))
            .is_some_and(|depth| depth < current);
        !extends_outer_router
            && bindings_used_by(expr, &self.file.test_code)
                .iter()
                .any(|name| self.visible_router(name) == Some(current))
    }

    pub(super) fn uses_only_nested_routers(&self, expr: &Expr) -> bool {
        let depths = bindings_used_by(expr, &self.file.test_code)
            .iter()
            .filter_map(|name| self.visible_router(name))
            .collect::<Vec<_>>();
        !depths.is_empty() && !depths.contains(&0)
    }

    fn in_scope(&mut self, end: LineColumn, visit: impl FnOnce(&mut Self)) {
        let outer_end = std::mem::replace(&mut self.scope_end, end);
        self.scope.blocks.push(Rc::new(BlockScope::default()));
        visit(self);
        self.scope.blocks.pop();
        self.scope_end = outer_end;
    }

    fn outside_function_returns(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.returns_from_function, false);
        visit(self);
        self.returns_from_function = outer;
    }
}

fn is_test_statement(statement: &Stmt) -> bool {
    match statement {
        Stmt::Local(local) => is_test_only(&local.attrs),
        Stmt::Expr(expr, _) => is_test_only_expr(expr),
        Stmt::Macro(call) => is_test_only(&call.attrs),
        Stmt::Item(_) => false,
    }
}

impl<'ast> Visit<'ast> for FunctionRouteAnalyzer<'_, '_> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        self.analyze_nested_block(block, BlockRole::Nested);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init {
            self.visit_local_init(init);
        }
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        self.bind_pattern(pat, pat.span().end());
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.in_scope(arm.span().end(), |analyzer| visit::visit_arm(analyzer, arm));
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.outside_function_returns(|analyzer| {
            analyzer.in_scope(closure.span().end(), |analyzer| {
                visit::visit_expr_closure(analyzer, closure);
            });
        });
    }

    fn visit_expr_async(&mut self, block: &'ast syn::ExprAsync) {
        self.outside_function_returns(|analyzer| visit::visit_expr_async(analyzer, block));
    }

    fn visit_expr_for_loop(&mut self, repeat: &'ast syn::ExprForLoop) {
        self.visit_expr(&repeat.expr);
        self.in_scope(repeat.span().end(), |analyzer| {
            analyzer.bind_pattern(&repeat.pat, repeat.expr.span().end());
            analyzer.visit_block(&repeat.body);
        });
    }

    fn visit_expr_if(&mut self, branch: &'ast syn::ExprIf) {
        self.in_scope(
            branch.then_branch.brace_token.span.close().end(),
            |analyzer| {
                analyzer.visit_expr(&branch.cond);
                analyzer.visit_block(&branch.then_branch);
            },
        );
        if let Some((_, otherwise)) = &branch.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_let(&mut self, condition: &'ast syn::ExprLet) {
        self.visit_expr(&condition.expr);
        self.bind_pattern(&condition.pat, condition.span().end());
    }

    fn visit_expr_while(&mut self, repeat: &'ast syn::ExprWhile) {
        self.in_scope(repeat.span().end(), |analyzer| {
            visit::visit_expr_while(analyzer, repeat);
        });
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let start = call_span(call).start();
        if self
            .file
            .serve_calls
            .iter()
            .any(|serve| serve.start() == start)
        {
            if let Some(router) = production_args(&call.args, &self.file.test_code).nth(1) {
                self.follow_served_router(router);
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "nest" || call.method == "merge" {
            let router = production_args(&call.args, &self.file.test_code).last();
            if let Some(Expr::Block(block)) = router.map(|router| method_chain(router).0) {
                self.analyze_nested_block(&block.block, BlockRole::MountedRouter);
            }
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
    }
}
