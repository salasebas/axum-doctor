use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{Expr, ExprCall, ExprMethodCall, ExprPath, Item, ItemFn, Path, Stmt};

use crate::config::DoctorConfig;
use crate::model::{Confidence, HttpMethod, SourceFile, SourceSpan, UnresolvedRouteReferenceKind};
use crate::source_index::production_args;

use super::materialize::TopologyMaterializer;
use super::model::{
    ExtractedTopology, FallbackCall, HandlerReference, LayerCall, MergeCall, MethodRouterCall,
    NestCall, RouteCall, RouterOperation, RouterReference, RouterSummary, Scope, StateCall,
    UnresolvedCall,
};
use super::paths::{
    auth_markers, expr_path_ident, expr_reference, is_router_constructor, method_router_calls,
    method_span, path_segments, qualified_function_key, registers_routes_macro, rooted_segments,
    route_path_literal, router_binding, router_id, span_start,
};
use super::symbols::FunctionSymbolIndex;

pub(super) fn extract_topology(
    file: &SourceFile,
    config: &DoctorConfig,
    symbols: &FunctionSymbolIndex,
) -> ExtractedTopology {
    let Some(parsed) = file.parsed() else {
        return ExtractedTopology::default();
    };

    let mut collector = FileRouteCollector {
        file,
        config,
        symbols,
        pending: BTreeMap::new(),
        router_extensions: BTreeMap::new(),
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
    router_extensions: BTreeMap<Vec<String>, BTreeSet<String>>,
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
                Item::Fn(function) if !self.file.test_code.contains(function.sig.ident.span()) => {
                    let key = qualified_function_key(module_path, &function.sig.ident.to_string());
                    order.push(key.clone());
                    self.pending.entry(key).or_default().push(RouterFunction {
                        module_path: module_path.clone(),
                        function,
                    });
                }
                Item::Impl(item) if item.trait_.is_some() => {
                    let syn::Type::Path(owner) = item.self_ty.as_ref() else {
                        continue;
                    };
                    if !owner
                        .path
                        .segments
                        .last()
                        .is_some_and(|s| s.ident == "Router")
                    {
                        continue;
                    }
                    let methods = self
                        .router_extensions
                        .entry(module_path.clone())
                        .or_default();
                    for member in &item.items {
                        let syn::ImplItem::Fn(method) = member else {
                            continue;
                        };
                        if !self.file.test_code.contains(method.sig.ident.span()) {
                            methods.insert(method.sig.ident.to_string());
                        }
                    }
                }
                Item::Mod(module) if !self.file.test_code.contains(module.ident.span()) => {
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
                scope: Scope::new(self.file, module_path, function),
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

    fn resolve_router(&mut self, scope: &Scope, path: &Path) -> Option<RouterSummary> {
        let segments = rooted_segments(path);
        let key = self
            .symbols
            .local_function_path(self.file, scope, &segments)?;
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
            materializer.materialize_root(&root);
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
    scope: Scope,
    collector: &'a mut FileRouteCollector<'file>,
    env: BTreeMap<String, RouterSummary>,
    candidate_roots: Vec<RouterSummary>,
    return_summary: Option<RouterSummary>,
}

impl FunctionRouteAnalyzer<'_, '_> {
    fn analyze_block(&mut self, statements: &[Stmt]) {
        for statement in statements {
            if self.file.test_code.contains(statement.span()) {
                continue;
            }
            match statement {
                Stmt::Local(local) => {
                    self.analyze_local(local);
                    self.scope.bind_pattern(&local.pat);
                }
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
        self.bind_router(name, &init.expr);
    }

    fn bind_router(&mut self, name: String, value: &Expr) {
        let (receiver, calls) = method_chain(value);
        if self.env.contains_key(&name) && expr_path_ident(receiver).as_ref() == Some(&name) {
            let operations = self.router_operations(calls);
            if let Some(summary) = self.env.get_mut(&name) {
                summary.operations.extend(operations);
            }
            return;
        }

        let Some(mut summary) = self.router_from_expr(value) else {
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
            self.bind_router(name, &assign.right);
            return;
        }

        let returned = match expr {
            Expr::Return(ret) => ret.expr.as_deref(),
            _ if is_tail_expression => Some(expr),
            _ => None,
        };
        let Some(returned) = returned else {
            return;
        };
        if let Some(inner) = ok_argument(returned, self.file) {
            if let Some(summary) = self.router_from_expr(inner) {
                self.push_candidate_root(summary);
            }
        } else if let Some(summary) = self.router_from_expr(returned) {
            self.return_summary = Some(summary.clone());
            self.push_candidate_root(summary);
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
            Expr::Call(call)
                if is_router_constructor(call, self.file, &self.scope, self.collector.symbols) =>
            {
                Some(self.new_router_summary(call.span(), Confidence::High))
            }
            Expr::Call(call) => self.router_from_function_call(call),
            Expr::MethodCall(_) => {
                let (receiver, calls) = method_chain(expr);
                let mut summary = self.router_from_expr(receiver).or_else(|| {
                    calls
                        .iter()
                        .any(|call| registers_routes_macro(call, self.file))
                        .then(|| self.new_router_summary(receiver.span(), Confidence::Low))
                })?;
                summary.operations.extend(self.router_operations(calls));
                Some(summary)
            }
            Expr::Path(path) => self.router_from_path(path),
            Expr::Group(group) => self.router_from_expr(&group.expr),
            Expr::Paren(paren) => self.router_from_expr(&paren.expr),
            Expr::Block(block) => {
                let Stmt::Expr(tail, None) = block
                    .block
                    .stmts
                    .iter()
                    .rfind(|statement| !self.file.test_code.contains(statement.span()))?
                else {
                    return None;
                };
                let outer = self.scope.clone();
                self.scope.add_bindings(self.file, &block.block);
                for statement in &block.block.stmts {
                    if let Stmt::Local(local) = statement {
                        if !self.file.test_code.contains(local.span()) {
                            self.scope.bind_pattern(&local.pat);
                        }
                    }
                }
                let summary = self.router_from_expr(tail);
                self.scope = outer;
                summary
            }
            _ => None,
        }
    }

    fn router_from_path(&mut self, path: &ExprPath) -> Option<RouterSummary> {
        let segments = path_segments(&path.path)?;
        if segments.len() == 1 {
            return self.env.get(segments.first()?).cloned();
        }

        self.collector.resolve_router(&self.scope, &path.path)
    }

    fn router_from_function_call(&mut self, call: &ExprCall) -> Option<RouterSummary> {
        if production_args(&call.args, &self.file.test_code)
            .next()
            .is_some()
        {
            return None;
        }
        let Expr::Path(function) = call.func.as_ref() else {
            return None;
        };
        let mut summary = self.collector.resolve_router(&self.scope, &function.path)?;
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
            label: None,
            span: source_span,
            operations: Vec::new(),
            initial_confidence,
        }
    }

    fn router_operations(&mut self, calls: Vec<&ExprMethodCall>) -> Vec<RouterOperation> {
        let mut operations = Vec::new();
        for call in calls.into_iter().rev() {
            self.append_method_call(&mut operations, call);
        }
        operations
    }

    fn append_method_call(
        &mut self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let name = method_call.method.to_string();
        match name.as_str() {
            "route" | "routes" => self.append_route_call(operations, method_call),
            "route_service" | "nest_service" => operations.push(RouterOperation::Service),
            "nest" => self.append_nest_call(operations, method_call),
            "merge" => self.append_merge_call(operations, method_call),
            "fallback" => self.append_fallback_call(operations, method_call),
            "layer" => self.append_router_layer_call(operations, method_call),
            "route_layer" => self.append_route_layer_call(operations, method_call),
            "with_state" => self.append_state_call(operations, method_call),
            _ if self
                .collector
                .router_extensions
                .get(&self.scope.module_path)
                .is_some_and(|methods| methods.contains(&name)) => {}
            "route_with_tsr" | "route_service_with_tsr" => {
                self.append_route_call(operations, method_call);
            }
            "typed_get" | "typed_post" | "typed_put" | "typed_patch" | "typed_delete"
            | "typed_head" | "typed_options" | "typed_trace" | "typed_connect" => {
                let mut args = production_args(&method_call.args, &self.file.test_code);
                if let (Some(handler), None) = (args.next(), args.next()) {
                    let handler = compact_reference(handler, self.file);
                    operations.push(RouterOperation::Unresolved(UnresolvedCall {
                        kind: UnresolvedRouteReferenceKind::Route,
                        reference: format!("{}({handler})", method_call.method),
                        span: method_span(self.file, method_call),
                        known_registrations: 1,
                    }));
                }
            }
            _ => {}
        }
    }

    fn append_route_call(
        &self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let mut args = production_args(&method_call.args, &self.file.test_code);
        let Some(first) = args.next() else {
            return;
        };
        let span = method_span(self.file, method_call);
        let unresolved = |kind, argument, known_registrations| {
            RouterOperation::Unresolved(UnresolvedCall {
                kind,
                reference: compact_reference(argument, self.file),
                span: span.clone(),
                known_registrations,
            })
        };
        if method_call.method == "routes" {
            operations.push(unresolved(UnresolvedRouteReferenceKind::Routes, first, 0));
            return;
        }
        let Some(method_router) = args.next() else {
            return;
        };
        let with_tsr = method_call.method == "route_with_tsr"
            || method_call.method == "route_service_with_tsr";
        if with_tsr && args.next().is_some() {
            return;
        }
        let Some(path) = route_path_literal(first) else {
            operations.push(unresolved(
                UnresolvedRouteReferenceKind::Route,
                first,
                if with_tsr { 2 } else { 0 },
            ));
            return;
        };
        if with_tsr && path == "/" {
            return;
        }
        let redirect = with_tsr.then(|| {
            path.strip_suffix('/')
                .map_or_else(|| format!("{path}/"), str::to_owned)
        });
        if method_call.method == "route_service_with_tsr" {
            operations.push(unresolved(UnresolvedRouteReferenceKind::Route, first, 1));
        } else if let Some(route) = self.method_route(path, method_router, span.clone()) {
            operations.push(route);
        } else {
            operations.push(unresolved(
                UnresolvedRouteReferenceKind::Route,
                method_router,
                usize::from(with_tsr),
            ));
        }
        if let Some(path) = redirect {
            operations.push(RouterOperation::Route(Rc::new(RouteCall {
                path,
                methods: vec![MethodRouterCall {
                    method: HttpMethod::Any,
                    handler: None,
                    auth_markers: Vec::new(),
                }],
                span,
            })));
        }
    }

    fn method_route(
        &self,
        path: String,
        method_router: &Expr,
        span: SourceSpan,
    ) -> Option<RouterOperation> {
        let mut method_calls =
            method_router_calls(method_router, &self.scope, self.config, self.file);
        if method_calls.is_empty() {
            return None;
        }
        method_calls.sort_by(|left, right| {
            left.method
                .cmp(&right.method)
                .then_with(|| left.handler_path().cmp(right.handler_path()))
        });
        method_calls.dedup_by(|left, right| {
            left.method == right.method && left.handler_path() == right.handler_path()
        });

        Some(RouterOperation::Route(Rc::new(RouteCall {
            path,
            methods: method_calls,
            span,
        })))
    }

    fn append_nest_call(
        &mut self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let mut args = production_args(&method_call.args, &self.file.test_code);
        let Some(prefix_expr) = args.next() else {
            return;
        };
        let Some(router_expr) = args.next() else {
            return;
        };
        let span = method_span(self.file, method_call);
        let reference = expr_reference(router_expr, self.file);
        let Some(prefix) = route_path_literal(prefix_expr) else {
            operations.push(RouterOperation::Unresolved(UnresolvedCall {
                kind: UnresolvedRouteReferenceKind::Nest,
                reference,
                span,
                known_registrations: 0,
            }));
            return;
        };

        let router = self.router_reference(router_expr, reference, span.clone());
        operations.push(RouterOperation::Nest(NestCall {
            prefix,
            router,
            span,
        }));
    }

    fn append_merge_call(
        &mut self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let Some(router_expr) = production_args(&method_call.args, &self.file.test_code).next()
        else {
            return;
        };
        let span = method_span(self.file, method_call);
        let reference = expr_reference(router_expr, self.file);
        let router = self.router_reference(router_expr, reference, span.clone());
        operations.push(RouterOperation::Merge(MergeCall { router, span }));
    }

    fn append_fallback_call(
        &mut self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let span = method_span(self.file, method_call);
        let handler = production_args(&method_call.args, &self.file.test_code)
            .next()
            .and_then(|expr| HandlerReference::from_expr(expr, &self.scope));
        operations.push(RouterOperation::Fallback(FallbackCall { handler, span }));
    }

    fn append_router_layer_call(
        &mut self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let Some(layer_expr) = production_args(&method_call.args, &self.file.test_code).next()
        else {
            return;
        };
        operations.push(RouterOperation::RouterLayer(
            self.layer_call(layer_expr, method_call),
        ));
    }

    fn append_route_layer_call(
        &mut self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let Some(layer_expr) = production_args(&method_call.args, &self.file.test_code).next()
        else {
            return;
        };
        operations.push(RouterOperation::RouteLayer(
            self.layer_call(layer_expr, method_call),
        ));
    }

    fn layer_call(&self, layer_expr: &Expr, method_call: &ExprMethodCall) -> LayerCall {
        LayerCall {
            layer: expr_reference(layer_expr, self.file),
            auth_markers: auth_markers(layer_expr, self.config, self.file),
            span: method_span(self.file, method_call),
        }
    }

    fn append_state_call(
        &mut self,
        operations: &mut Vec<RouterOperation>,
        method_call: &ExprMethodCall,
    ) {
        let Some(state_expr) = production_args(&method_call.args, &self.file.test_code).next()
        else {
            return;
        };
        operations.push(RouterOperation::State(StateCall {
            state: expr_reference(state_expr, self.file),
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

fn ok_argument<'a>(expr: &'a Expr, file: &'a SourceFile) -> Option<&'a Expr> {
    let Expr::Call(call) = expr else {
        return None;
    };
    let Expr::Path(path) = call.func.as_ref() else {
        return None;
    };
    if path.qself.is_some() || !path.path.is_ident("Ok") {
        return None;
    }
    let mut args = production_args(&call.args, &file.test_code);
    let inner = args.next()?;
    args.next().is_none().then_some(inner)
}

fn compact_reference(expr: &Expr, file: &SourceFile) -> String {
    expr_reference(expr, file)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn method_chain(mut expr: &Expr) -> (&Expr, Vec<&ExprMethodCall>) {
    let mut calls = Vec::new();
    while let Expr::MethodCall(call) = expr {
        calls.push(call);
        expr = &call.receiver;
    }
    (expr, calls)
}
