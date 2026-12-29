use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{Expr, ExprCall, ExprMethodCall, ExprPath, Item, ItemFn, Stmt};
use web_doctor_core::rust_rules::is_test_only;

use crate::config::DoctorConfig;
use crate::model::{Confidence, SourceFile, SourceSpan, UnresolvedRouteReferenceKind};

use super::materialize::TopologyMaterializer;
use super::model::{
    ExtractedTopology, FallbackCall, HandlerReference, LayerCall, MergeCall, NestCall, RouteCall,
    RouterOperation, RouterReference, RouterSummary, StateCall, UnresolvedCall,
};
use super::paths::{
    auth_markers, expr_path_ident, expr_reference, is_router_constructor, method_router_calls,
    method_span, path_segments, qualified_function_key, registers_routes_macro, route_path_literal,
    router_binding, router_id, span_start,
};
use super::symbols::{Caller, FunctionSymbolIndex};

pub(super) fn extract_topology(
    file: &SourceFile,
    config: &DoctorConfig,
    symbols: &FunctionSymbolIndex,
) -> ExtractedTopology {
    let Ok(parsed) = &file.syntax else {
        return ExtractedTopology::default();
    };

    let mut collector = FileRouteCollector {
        file,
        config,
        symbols,
        pending: BTreeMap::new(),
        function_routers: BTreeMap::new(),
        candidate_roots: Vec::new(),
        referenced_router_ids: BTreeSet::new(),
    };
    let mut order = Vec::new();
    collector.index_items(&parsed.items, &mut file.module_path.clone(), &mut order);
    for key in order {
        collector.collect_function(&key);
    }
    collector.into_topology()
}

struct RouterFunction<'a> {
    module_path: Vec<String>,
    function: &'a ItemFn,
}

struct FileRouteCollector<'a> {
    file: &'a SourceFile,
    config: &'a DoctorConfig,
    symbols: &'a FunctionSymbolIndex,
    pending: BTreeMap<String, Vec<RouterFunction<'a>>>,
    function_routers: BTreeMap<String, RouterSummary>,
    candidate_roots: Vec<RouterSummary>,
    referenced_router_ids: BTreeSet<String>,
}

impl<'a> FileRouteCollector<'a> {
    fn index_items(
        &mut self,
        items: &'a [Item],
        module_path: &mut Vec<String>,
        order: &mut Vec<String>,
    ) {
        for item in items {
            match item {
                Item::Fn(function) => {
                    let key = qualified_function_key(module_path, &function.sig.ident.to_string());
                    order.push(key.clone());
                    self.pending.entry(key).or_default().push(RouterFunction {
                        module_path: module_path.clone(),
                        function,
                    });
                }
                Item::Mod(module) => {
                    let Some((_, items)) = &module.content else {
                        continue;
                    };
                    module_path.push(module.ident.to_string());
                    self.index_items(items, module_path, order);
                    module_path.pop();
                }
                _ => {}
            }
        }
    }

    fn collect_function(&mut self, key: &str) {
        let Some(functions) = self.pending.remove(key) else {
            return;
        };
        for RouterFunction {
            module_path,
            function,
        } in functions
        {
            let mut analyzer = FunctionRouteAnalyzer {
                file: self.file,
                config: self.config,
                module_path,
                test_only: is_test_only(&function.attrs),
                collector: self,
                env: BTreeMap::new(),
                candidate_roots: Vec::new(),
                return_summary: None,
            };
            analyzer.analyze_block(&function.block.stmts);
            if let Some(summary) = analyzer.return_summary {
                analyzer
                    .collector
                    .function_routers
                    .insert(key.to_owned(), summary);
            }
            analyzer
                .collector
                .candidate_roots
                .extend(analyzer.candidate_roots);
        }
    }

    fn resolve_router(
        &mut self,
        module_path: &[String],
        test_only: bool,
        segments: &[String],
    ) -> Option<RouterSummary> {
        let caller = Caller {
            package: &self.file.package,
            module: module_path,
            test_only,
        };
        let (key, _) = self.symbols.resolve_function_path(caller, segments)?;
        self.collect_function(&key);
        self.function_routers.get(&key).cloned()
    }

    fn into_topology(self) -> ExtractedTopology {
        let mut materializer = TopologyMaterializer {
            symbols: self.symbols,
            routes: Vec::new(),
            routers: Vec::new(),
            unresolved_references: Vec::new(),
            handler_keys: Vec::new(),
            materialized_roots: BTreeSet::new(),
        };

        for root in self.candidate_roots {
            if self.referenced_router_ids.contains(&root.id)
                || !materializer.materialized_roots.insert(root.id.clone())
            {
                continue;
            }
            let routes = materializer.materialize_summary(&root, "", &[]);
            materializer
                .routes
                .extend(routes.into_iter().map(|route| route.info));
        }

        let mut seen = BTreeSet::new();
        materializer
            .unresolved_references
            .retain(|reference| seen.insert((reference.span.line, reference.span.column)));
        ExtractedTopology {
            routes: materializer.routes,
            routers: materializer.routers,
            unresolved_references: materializer.unresolved_references,
            handler_keys: materializer.handler_keys,
        }
    }
}

struct FunctionRouteAnalyzer<'a, 'file> {
    file: &'a SourceFile,
    config: &'a DoctorConfig,
    module_path: Vec<String>,
    test_only: bool,
    collector: &'a mut FileRouteCollector<'file>,
    env: BTreeMap<String, RouterSummary>,
    candidate_roots: Vec<RouterSummary>,
    return_summary: Option<RouterSummary>,
}

impl FunctionRouteAnalyzer<'_, '_> {
    fn analyze_block(&mut self, statements: &[Stmt]) {
        for statement in statements {
            match statement {
                Stmt::Local(local) => self.analyze_local(local),
                Stmt::Expr(expr, semicolon) => {
                    self.analyze_expression_statement(expr, semicolon.is_none());
                }
                Stmt::Item(_) | Stmt::Macro(_) => {}
            }
        }

        for summary in std::mem::take(&mut self.env).into_values() {
            self.push_candidate_root(summary);
        }
    }

    fn analyze_local(&mut self, local: &syn::Local) {
        let Some(init) = &local.init else {
            return;
        };
        let Some(name) = router_binding(&local.pat, &init.expr) else {
            return;
        };
        let Some(mut summary) = self.router_from_expr(&init.expr) else {
            return;
        };
        summary.label = Some(name.clone());
        self.env.insert(name, summary);
    }

    fn analyze_expression_statement(&mut self, expr: &Expr, is_tail_expression: bool) {
        if let Expr::Assign(assign) = expr {
            let Some(name) = expr_path_ident(&assign.left) else {
                return;
            };
            let Some(mut summary) = self.router_from_expr(&assign.right) else {
                return;
            };
            summary.label = Some(name.clone());
            self.env.insert(name, summary);
            return;
        }

        if let Expr::Return(return_expr) = expr {
            if let Some(expr) = &return_expr.expr {
                if let Some(summary) = self.router_from_expr(expr) {
                    self.return_summary = Some(summary.clone());
                    self.push_candidate_root(summary);
                }
            }
            return;
        }

        if is_tail_expression {
            if let Some(summary) = self.router_from_expr(expr) {
                self.return_summary = Some(summary.clone());
                self.push_candidate_root(summary);
            }
        }
    }

    fn push_candidate_root(&mut self, summary: RouterSummary) {
        if let Some(existing) = self
            .candidate_roots
            .iter_mut()
            .find(|candidate| candidate.id == summary.id)
        {
            if summary.operations.len() > existing.operations.len()
                && summary.operations.starts_with(&existing.operations)
            {
                *existing = summary;
            }
        } else {
            self.candidate_roots.push(summary);
        }
    }

    fn router_from_expr(&mut self, expr: &Expr) -> Option<RouterSummary> {
        match expr {
            Expr::Call(call) if is_router_constructor(call) => {
                Some(self.new_router_summary(call.span(), Confidence::High))
            }
            Expr::Call(call) => self.router_from_function_call(call),
            Expr::MethodCall(_) => {
                let mut receiver = expr;
                let mut calls = Vec::new();
                while let Expr::MethodCall(call) = receiver {
                    calls.push(call);
                    receiver = &call.receiver;
                }
                let mut summary = self.router_from_expr(receiver).or_else(|| {
                    calls
                        .iter()
                        .any(|call| registers_routes_macro(call))
                        .then(|| self.new_router_summary(receiver.span(), Confidence::Low))
                })?;
                for call in calls.into_iter().rev() {
                    self.append_method_call(&mut summary, call);
                }
                Some(summary)
            }
            Expr::Path(path) => self.router_from_path(path),
            Expr::Group(group) => self.router_from_expr(&group.expr),
            Expr::Paren(paren) => self.router_from_expr(&paren.expr),
            Expr::Block(block) => block
                .block
                .stmts
                .last()
                .and_then(|statement| match statement {
                    Stmt::Expr(expr, None) => self.router_from_expr(expr),
                    _ => None,
                }),
            _ => None,
        }
    }

    fn router_from_path(&mut self, path: &ExprPath) -> Option<RouterSummary> {
        let segments = path_segments(&path.path)?;
        if segments.len() == 1 {
            return self.env.get(segments.first()?).cloned();
        }

        self.collector
            .resolve_router(&self.module_path, self.test_only, &segments)
    }

    fn router_from_function_call(&mut self, call: &ExprCall) -> Option<RouterSummary> {
        if !call.args.is_empty() {
            return None;
        }
        let Expr::Path(function) = call.func.as_ref() else {
            return None;
        };
        let segments = path_segments(&function.path)?;
        let mut summary =
            self.collector
                .resolve_router(&self.module_path, self.test_only, &segments)?;
        self.collector.referenced_router_ids.insert(summary.id);
        let start = span_start(call.span());
        summary.span = self.file.span_at(start.line, start.column + 1);
        summary.id = router_id(self.file, &summary.span);
        Some(summary)
    }

    fn new_router_summary(&self, span: Span, initial_confidence: Confidence) -> RouterSummary {
        let start = span_start(span);
        let source_span = self.file.span_at(start.line, start.column + 1);
        RouterSummary {
            id: router_id(self.file, &source_span),
            package: self.file.package.clone(),
            module_path: self.module_path.clone(),
            test_only: self.test_only,
            label: None,
            span: source_span,
            operations: Vec::new(),
            initial_confidence,
        }
    }

    fn append_method_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        if method_call.method == "route" || method_call.method == "routes" {
            self.append_route_call(summary, method_call);
        } else if method_call.method == "nest" {
            self.append_nest_call(summary, method_call);
        } else if method_call.method == "merge" {
            self.append_merge_call(summary, method_call);
        } else if method_call.method == "fallback" {
            self.append_fallback_call(summary, method_call);
        } else if method_call.method == "layer" {
            self.append_router_layer_call(summary, method_call);
        } else if method_call.method == "route_layer" {
            self.append_route_layer_call(summary, method_call);
        } else if method_call.method == "with_state" {
            self.append_state_call(summary, method_call);
        }
    }

    fn append_route_call(&self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        let mut args = method_call.args.iter();
        let Some(first) = args.next() else {
            return;
        };
        let span = method_span(self.file, method_call);
        let unresolved = |kind, argument| {
            RouterOperation::Unresolved(UnresolvedCall {
                kind,
                reference: expr_reference(argument)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                span: span.clone(),
            })
        };
        if method_call.method == "routes" {
            summary
                .operations
                .push(unresolved(UnresolvedRouteReferenceKind::Routes, first));
            return;
        }
        let Some(method_router) = args.next() else {
            return;
        };
        let Some(path) = route_path_literal(first) else {
            summary
                .operations
                .push(unresolved(UnresolvedRouteReferenceKind::Route, first));
            return;
        };
        let mut method_calls = method_router_calls(method_router, self.config);
        if method_calls.is_empty() {
            summary.operations.push(unresolved(
                UnresolvedRouteReferenceKind::Route,
                method_router,
            ));
            return;
        }
        method_calls.sort_by(|left, right| {
            left.method
                .cmp(&right.method)
                .then_with(|| left.handler_path().cmp(right.handler_path()))
        });
        method_calls.dedup_by(|left, right| {
            left.method == right.method && left.handler_path() == right.handler_path()
        });

        summary.operations.push(RouterOperation::Route(RouteCall {
            path,
            methods: method_calls,
            span,
        }));
    }

    fn append_nest_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        let mut args = method_call.args.iter();
        let Some(prefix_expr) = args.next() else {
            return;
        };
        let Some(router_expr) = args.next() else {
            return;
        };
        let span = method_span(self.file, method_call);
        let reference = expr_reference(router_expr);
        let Some(prefix) = route_path_literal(prefix_expr) else {
            summary
                .operations
                .push(RouterOperation::Unresolved(UnresolvedCall {
                    kind: UnresolvedRouteReferenceKind::Nest,
                    reference,
                    span,
                }));
            return;
        };

        let router = self.router_reference(router_expr, reference, span.clone());
        summary.operations.push(RouterOperation::Nest(NestCall {
            prefix,
            router,
            span,
        }));
    }

    fn append_merge_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        let Some(router_expr) = method_call.args.iter().next() else {
            return;
        };
        let span = method_span(self.file, method_call);
        let reference = expr_reference(router_expr);
        let router = self.router_reference(router_expr, reference, span.clone());
        summary
            .operations
            .push(RouterOperation::Merge(MergeCall { router, span }));
    }

    fn append_fallback_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        let span = method_span(self.file, method_call);
        let handler = method_call
            .args
            .iter()
            .next()
            .and_then(HandlerReference::from_expr);
        summary
            .operations
            .push(RouterOperation::Fallback(FallbackCall { handler, span }));
    }

    fn append_router_layer_call(
        &mut self,
        summary: &mut RouterSummary,
        method_call: &ExprMethodCall,
    ) {
        let Some(layer_expr) = method_call.args.iter().next() else {
            return;
        };
        summary.operations.push(RouterOperation::RouterLayer(
            self.layer_call(layer_expr, method_call),
        ));
    }

    fn append_route_layer_call(
        &mut self,
        summary: &mut RouterSummary,
        method_call: &ExprMethodCall,
    ) {
        let Some(layer_expr) = method_call.args.iter().next() else {
            return;
        };
        summary.operations.push(RouterOperation::RouteLayer(
            self.layer_call(layer_expr, method_call),
        ));
    }

    fn layer_call(&self, layer_expr: &Expr, method_call: &ExprMethodCall) -> LayerCall {
        LayerCall {
            layer: expr_reference(layer_expr),
            auth_markers: auth_markers(layer_expr, self.config),
            span: method_span(self.file, method_call),
        }
    }

    fn append_state_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        let Some(state_expr) = method_call.args.iter().next() else {
            return;
        };
        summary.operations.push(RouterOperation::State(StateCall {
            state: expr_reference(state_expr),
            span: method_span(self.file, method_call),
        }));
    }

    fn router_reference(
        &mut self,
        router_expr: &Expr,
        reference: String,
        span: SourceSpan,
    ) -> RouterReference {
        let summary = self.router_from_expr(router_expr);
        if let Some(summary) = &summary {
            self.collector
                .referenced_router_ids
                .insert(summary.id.clone());
        }
        let confidence = if summary.is_some() {
            Confidence::High
        } else {
            Confidence::Low
        };
        RouterReference {
            summary: summary.map(Box::new),
            reference,
            span,
            confidence,
        }
    }
}
