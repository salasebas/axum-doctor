use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{Expr, ExprCall, ExprMethodCall, ExprPath, Item, ItemFn, Stmt};

use crate::config::DoctorConfig;
use crate::model::{Confidence, SourceFile, SourceSpan, UnresolvedRouteReferenceKind};

use super::materialize::TopologyMaterializer;
use super::model::{
    ExtractedTopology, FallbackCall, HandlerReference, LayerCall, MergeCall, NestCall, RouteCall,
    RouterOperation, RouterReference, RouterSummary, StateCall, UnresolvedCall,
};
use super::paths::{
    auth_markers, expr_path_ident, expr_reference, is_router_new_call, method_router_calls,
    method_span, pat_ident, path_segments, qualified_function_key, route_path_literal, router_id,
    span_snippet, span_start,
};
use super::symbols::FunctionSymbolIndex;

pub(super) fn extract_topology(
    file: &SourceFile,
    config: &DoctorConfig,
    symbols: &FunctionSymbolIndex,
) -> ExtractedTopology {
    let Ok(parsed) = syn::parse_file(&file.text) else {
        return ExtractedTopology::default();
    };

    let mut first_pass = FileRouteCollector::new(file, config, symbols, BTreeMap::new());
    first_pass.collect_items(&parsed.items);
    let function_routers = first_pass.function_routers;

    let mut second_pass = FileRouteCollector::new(file, config, symbols, function_routers);
    second_pass.collect_items(&parsed.items);
    second_pass.into_topology()
}

struct FileRouteCollector<'a> {
    file: &'a SourceFile,
    config: &'a DoctorConfig,
    symbols: &'a FunctionSymbolIndex,
    module_path: Vec<String>,
    function_routers: BTreeMap<String, RouterSummary>,
    candidate_roots: Vec<RouterSummary>,
    referenced_router_ids: BTreeSet<String>,
}

impl<'a> FileRouteCollector<'a> {
    fn new(
        file: &'a SourceFile,
        config: &'a DoctorConfig,
        symbols: &'a FunctionSymbolIndex,
        function_routers: BTreeMap<String, RouterSummary>,
    ) -> Self {
        Self {
            file,
            config,
            symbols,
            module_path: file.module_path.clone(),
            function_routers,
            candidate_roots: Vec::new(),
            referenced_router_ids: BTreeSet::new(),
        }
    }

    fn collect_items(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Fn(function) => self.collect_function(function),
                Item::Mod(module) => {
                    let Some((_, items)) = &module.content else {
                        continue;
                    };
                    self.module_path.push(module.ident.to_string());
                    self.collect_items(items);
                    self.module_path.pop();
                }
                _ => {}
            }
        }
    }

    fn collect_function(&mut self, function: &ItemFn) {
        let mut analyzer = FunctionRouteAnalyzer {
            file: self.file,
            config: self.config,
            symbols: self.symbols,
            module_path: self.module_path.clone(),
            function_routers: &self.function_routers,
            env: BTreeMap::new(),
            candidate_roots: Vec::new(),
            referenced_router_ids: BTreeSet::new(),
            return_summary: None,
        };
        analyzer.analyze_block(&function.block.stmts);

        let return_summary = analyzer.return_summary.clone();
        let candidate_roots = std::mem::take(&mut analyzer.candidate_roots);
        let referenced_router_ids = std::mem::take(&mut analyzer.referenced_router_ids);
        drop(analyzer);

        if let Some(return_summary) = return_summary {
            let key = qualified_function_key(&self.module_path, &function.sig.ident.to_string());
            self.function_routers.insert(key, return_summary);
        }

        self.candidate_roots.extend(candidate_roots);
        self.referenced_router_ids.extend(referenced_router_ids);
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

        ExtractedTopology {
            routes: materializer.routes,
            routers: materializer.routers,
            unresolved_references: materializer.unresolved_references,
            handler_keys: materializer.handler_keys,
        }
    }
}

struct FunctionRouteAnalyzer<'a> {
    file: &'a SourceFile,
    config: &'a DoctorConfig,
    symbols: &'a FunctionSymbolIndex,
    module_path: Vec<String>,
    function_routers: &'a BTreeMap<String, RouterSummary>,
    env: BTreeMap<String, RouterSummary>,
    candidate_roots: Vec<RouterSummary>,
    referenced_router_ids: BTreeSet<String>,
    return_summary: Option<RouterSummary>,
}

impl FunctionRouteAnalyzer<'_> {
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

        let mut candidate_ids = self
            .candidate_roots
            .iter()
            .map(|summary| summary.id.clone())
            .collect::<BTreeSet<_>>();
        for summary in self.env.values() {
            if !self.referenced_router_ids.contains(&summary.id)
                && candidate_ids.insert(summary.id.clone())
            {
                self.candidate_roots.push(summary.clone());
            }
        }
    }

    fn analyze_local(&mut self, local: &syn::Local) {
        let Some(init) = &local.init else {
            return;
        };
        let Some(name) = pat_ident(&local.pat) else {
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
        if !self
            .candidate_roots
            .iter()
            .any(|candidate| candidate.id == summary.id)
        {
            self.candidate_roots.push(summary);
        }
    }

    fn router_from_expr(&mut self, expr: &Expr) -> Option<RouterSummary> {
        match expr {
            Expr::Call(call) if is_router_new_call(call) => {
                Some(self.new_router_summary(call.span()))
            }
            Expr::Call(call) => self.router_from_function_call(call),
            Expr::MethodCall(method_call) => {
                let mut summary = self.router_from_expr(&method_call.receiver)?;
                self.append_method_call(&mut summary, method_call);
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

    fn router_from_path(&self, path: &ExprPath) -> Option<RouterSummary> {
        let segments = path_segments(&path.path)?;
        if segments.len() == 1 {
            return self.env.get(segments.first()?).cloned();
        }

        let (qualified_path, _) =
            self.symbols
                .resolve_function_path(&self.file.package, &self.module_path, &segments)?;
        self.function_routers.get(&qualified_path).cloned()
    }

    fn router_from_function_call(&self, call: &ExprCall) -> Option<RouterSummary> {
        if !call.args.is_empty() {
            return None;
        }
        let Expr::Path(function) = call.func.as_ref() else {
            return None;
        };
        let segments = path_segments(&function.path)?;
        let (qualified_path, _) =
            self.symbols
                .resolve_function_path(&self.file.package, &self.module_path, &segments)?;
        self.function_routers.get(&qualified_path).cloned()
    }

    fn new_router_summary(&self, span: Span) -> RouterSummary {
        let start = span_start(span);
        let source_span = self.file.span_at(start.line, start.column + 1);
        RouterSummary {
            id: router_id(self.file, &source_span),
            package: self.file.package.clone(),
            module_path: self.module_path.clone(),
            label: None,
            span: source_span,
            operations: Vec::new(),
            confidence: Confidence::High,
        }
    }

    fn append_method_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        if method_call.method == "route" {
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

    fn append_route_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        let mut args = method_call.args.iter();
        let Some(path) = args.next().and_then(route_path_literal) else {
            return;
        };
        let Some(method_router) = args.next() else {
            return;
        };
        let mut method_calls = method_router_calls(method_router);
        if method_calls.is_empty() {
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

        let span = method_span(self.file, method_call);
        let route_source = span_snippet(&self.file.text, method_call.span());
        summary.operations.push(RouterOperation::Route(RouteCall {
            path,
            methods: method_calls,
            span,
            auth_markers: auth_markers(&route_source, self.config),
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
        let reference = expr_reference(router_expr, &self.file.text);
        let Some(prefix) = route_path_literal(prefix_expr) else {
            summary.confidence = Confidence::Low;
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
        let reference = expr_reference(router_expr, &self.file.text);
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
        summary
            .operations
            .push(RouterOperation::RouterLayer(LayerCall {
                layer: expr_reference(layer_expr, &self.file.text),
                span: method_span(self.file, method_call),
            }));
    }

    fn append_route_layer_call(
        &mut self,
        summary: &mut RouterSummary,
        method_call: &ExprMethodCall,
    ) {
        let Some(layer_expr) = method_call.args.iter().next() else {
            return;
        };
        summary
            .operations
            .push(RouterOperation::RouteLayer(LayerCall {
                layer: expr_reference(layer_expr, &self.file.text),
                span: method_span(self.file, method_call),
            }));
    }

    fn append_state_call(&mut self, summary: &mut RouterSummary, method_call: &ExprMethodCall) {
        let Some(state_expr) = method_call.args.iter().next() else {
            return;
        };
        summary.operations.push(RouterOperation::State(StateCall {
            state: expr_reference(state_expr, &self.file.text),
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
            self.referenced_router_ids.insert(summary.id.clone());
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
