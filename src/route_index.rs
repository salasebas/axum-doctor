use std::collections::{BTreeMap, BTreeSet};

use crate::config::DoctorConfig;
use crate::model::{
    Confidence, FallbackInfo, HttpMethod, MergeEdge, NestedRouterEdge, RouteIndex, RouteInfo,
    RouteLayer, RouteNode, RouterLayer, RouterTopology, SourceFile, SourceIndex, SourceSpan,
    StateAttachment, UnresolvedRouteReference, UnresolvedRouteReferenceKind, UseImport,
};
use camino::Utf8PathBuf;
use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{Expr, ExprCall, ExprMethodCall, ExprPath, Item, ItemFn, Lit, Pat, Path, Stmt};

/// Build an Axum route topology index from Rust syntax.
#[must_use]
pub fn build_route_index(source_index: &mut SourceIndex, config: &DoctorConfig) -> RouteIndex {
    let symbols = FunctionSymbolIndex::new(source_index);
    let mut topology = ExtractedTopology::default();
    for file in &source_index.files {
        topology.extend(extract_topology(file, config, &symbols));
    }

    for handler_key in &topology.handler_keys {
        for file in source_index.files.iter_mut().filter(|file| {
            file.package == handler_key.package && file.relative_path == handler_key.file
        }) {
            for function in &mut file.functions {
                if function.start_line == handler_key.start_line
                    && function.name == handler_key.name
                {
                    function.is_handler = true;
                }
            }
        }
    }

    RouteIndex {
        routes: topology.routes,
        routers: topology.routers,
        unresolved_references: topology.unresolved_references,
    }
}

fn extract_topology(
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

#[derive(Debug, Default)]
struct ExtractedTopology {
    routes: Vec<RouteInfo>,
    routers: Vec<RouterTopology>,
    unresolved_references: Vec<UnresolvedRouteReference>,
    handler_keys: Vec<FunctionSymbolKey>,
}

impl ExtractedTopology {
    fn extend(&mut self, other: Self) {
        self.routes.extend(other.routes);
        self.routers.extend(other.routers);
        self.unresolved_references
            .extend(other.unresolved_references);
        self.handler_keys.extend(other.handler_keys);
    }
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

struct TopologyMaterializer<'a> {
    symbols: &'a FunctionSymbolIndex,
    routes: Vec<RouteInfo>,
    routers: Vec<RouterTopology>,
    unresolved_references: Vec<UnresolvedRouteReference>,
    handler_keys: Vec<FunctionSymbolKey>,
    materialized_roots: BTreeSet<String>,
}

impl TopologyMaterializer<'_> {
    fn materialize_summary(
        &mut self,
        summary: &RouterSummary,
        prefix: &str,
        inherited_state: &[String],
    ) -> Vec<MaterializedRoute> {
        let mut routes = Vec::<MaterializedRoute>::new();
        let mut nested = Vec::new();
        let mut merges = Vec::new();
        let mut fallbacks = Vec::new();
        let mut route_layers = Vec::new();
        let mut router_layers = Vec::new();
        let mut state = Vec::new();
        let mut unresolved_references = Vec::new();
        let mut active_state = inherited_state.to_vec();
        let mut confidence = summary.confidence;

        for operation in &summary.operations {
            match operation {
                RouterOperation::Route(route) => {
                    self.materialize_route_call(summary, prefix, route, &active_state, &mut routes);
                }
                RouterOperation::Nest(nest) => {
                    let child_id = nest.router.summary.as_ref().map(|child| child.id.clone());
                    nested.push(NestedRouterEdge {
                        parent_router_id: summary.id.clone(),
                        child_router_id: child_id,
                        prefix: nest.prefix.clone(),
                        span: nest.span.clone(),
                        confidence: nest.router.confidence,
                        unresolved_reference: nest
                            .router
                            .summary
                            .is_none()
                            .then(|| nest.router.reference.clone()),
                    });
                    if let Some(child) = &nest.router.summary {
                        let nested_prefix = join_paths(prefix, &nest.prefix);
                        routes.extend(self.materialize_summary(
                            child,
                            &nested_prefix,
                            &active_state,
                        ));
                    } else {
                        confidence = Confidence::Low;
                        unresolved_references.push(self.unresolved_reference(
                            summary,
                            UnresolvedRouteReferenceKind::Nest,
                            &nest.router.reference,
                            &nest.router.span,
                        ));
                    }
                }
                RouterOperation::Merge(merge) => {
                    let child_id = merge.router.summary.as_ref().map(|child| child.id.clone());
                    merges.push(MergeEdge {
                        parent_router_id: summary.id.clone(),
                        child_router_id: child_id,
                        span: merge.span.clone(),
                        confidence: merge.router.confidence,
                        unresolved_reference: merge
                            .router
                            .summary
                            .is_none()
                            .then(|| merge.router.reference.clone()),
                    });
                    if let Some(child) = &merge.router.summary {
                        routes.extend(self.materialize_summary(child, prefix, &active_state));
                    } else {
                        confidence = Confidence::Low;
                        unresolved_references.push(self.unresolved_reference(
                            summary,
                            UnresolvedRouteReferenceKind::Merge,
                            &merge.router.reference,
                            &merge.router.span,
                        ));
                    }
                }
                RouterOperation::Fallback(fallback) => {
                    let (handler_name, handler_qualified_path, handler_key, handler_confidence) =
                        self.resolve_handler(summary, fallback.handler.as_ref());
                    if let Some(handler_key) = handler_key {
                        self.push_handler_key(handler_key);
                    }
                    fallbacks.push(FallbackInfo {
                        router_id: summary.id.clone(),
                        handler: handler_name,
                        handler_qualified_path,
                        span: fallback.span.clone(),
                        confidence: handler_confidence,
                    });
                    confidence = min_confidence(confidence, handler_confidence);
                }
                RouterOperation::RouteLayer(layer) => {
                    let before = routes.len();
                    for route in &mut routes {
                        route.info.route_layers.push(layer.layer.clone());
                        route.info.layers.push(layer.layer.clone());
                    }
                    route_layers.push(RouteLayer {
                        router_id: summary.id.clone(),
                        layer: layer.layer.clone(),
                        span: layer.span.clone(),
                        routes_before: before,
                        routes_after: 0,
                        confidence: Confidence::High,
                    });
                }
                RouterOperation::RouterLayer(layer) => {
                    let before = routes.len();
                    for route in &mut routes {
                        route.info.router_layers.push(layer.layer.clone());
                        route.info.layers.push(layer.layer.clone());
                    }
                    router_layers.push(RouterLayer {
                        router_id: summary.id.clone(),
                        layer: layer.layer.clone(),
                        span: layer.span.clone(),
                        routes_before: before,
                        routes_after: 0,
                        confidence: Confidence::High,
                    });
                }
                RouterOperation::State(state_call) => {
                    let state_value = state_call.state.clone();
                    for route in &mut routes {
                        push_unique_string(&mut route.info.state, state_value.clone());
                    }
                    push_unique_string(&mut active_state, state_value.clone());
                    state.push(StateAttachment {
                        router_id: summary.id.clone(),
                        state: state_value,
                        span: state_call.span.clone(),
                        confidence: Confidence::High,
                    });
                }
                RouterOperation::Unresolved(unresolved) => {
                    confidence = Confidence::Low;
                    unresolved_references.push(self.unresolved_reference(
                        summary,
                        unresolved.kind,
                        &unresolved.reference,
                        &unresolved.span,
                    ));
                }
            }
        }

        let total_routes = routes.len();
        for layer in &mut route_layers {
            layer.routes_after = total_routes.saturating_sub(layer.routes_before);
        }
        for layer in &mut router_layers {
            layer.routes_after = total_routes.saturating_sub(layer.routes_before);
        }

        let route_nodes = routes
            .iter()
            .map(|route| RouteNode {
                id: route.id.clone(),
                router_id: summary.id.clone(),
                route: route.info.clone(),
            })
            .collect::<Vec<_>>();

        self.unresolved_references
            .extend(unresolved_references.iter().cloned());
        self.routers.push(RouterTopology {
            id: summary.id.clone(),
            package: summary.package.clone(),
            label: summary.label.clone(),
            span: summary.span.clone(),
            routes: route_nodes,
            nested,
            merges,
            fallbacks,
            route_layers,
            router_layers,
            state,
            unresolved_references,
            confidence,
        });

        routes
    }

    fn materialize_route_call(
        &mut self,
        summary: &RouterSummary,
        prefix: &str,
        route: &RouteCall,
        active_state: &[String],
        routes: &mut Vec<MaterializedRoute>,
    ) {
        let effective_path = join_paths(prefix, &route.path);
        let canonical_path = canonicalize_route(&effective_path);
        for method_call in &route.methods {
            let (handler_name, handler_qualified_path, handler_key, handler_confidence) =
                self.resolve_handler(summary, method_call.handler.as_ref());
            if let Some(handler_key) = handler_key {
                self.push_handler_key(handler_key);
            }

            let route_id = format!(
                "{}:{}:{}:{}",
                summary.id,
                method_call.method.as_str(),
                effective_path,
                route.span.line
            );
            routes.push(MaterializedRoute {
                id: route_id,
                info: RouteInfo {
                    package: summary.package.clone(),
                    method: method_call.method,
                    router_id: summary.id.clone(),
                    declared_path: route.path.clone(),
                    path: effective_path.clone(),
                    canonical_path: canonical_path.clone(),
                    handler_name,
                    handler_qualified_path,
                    span: route.span.clone(),
                    layers: Vec::new(),
                    route_layers: Vec::new(),
                    router_layers: Vec::new(),
                    state: active_state.to_vec(),
                    auth_markers: route.auth_markers.clone(),
                    confidence: handler_confidence,
                },
            });
        }
    }

    fn resolve_handler(
        &self,
        summary: &RouterSummary,
        handler: Option<&HandlerReference>,
    ) -> (
        Option<String>,
        Option<String>,
        Option<FunctionSymbolKey>,
        Confidence,
    ) {
        if let Some(handler) = handler {
            let resolution = self
                .symbols
                .resolve(&summary.package, &summary.module_path, handler);
            (
                Some(handler.display_name.clone()),
                Some(
                    resolution
                        .qualified_path
                        .unwrap_or_else(|| handler.source_path.clone()),
                ),
                resolution.key,
                resolution.confidence,
            )
        } else {
            (None, None, None, Confidence::Low)
        }
    }

    fn unresolved_reference(
        &self,
        summary: &RouterSummary,
        kind: UnresolvedRouteReferenceKind,
        reference: &str,
        span: &SourceSpan,
    ) -> UnresolvedRouteReference {
        UnresolvedRouteReference {
            package: summary.package.clone(),
            router_id: summary.id.clone(),
            kind,
            reference: reference.to_string(),
            span: span.clone(),
            confidence: Confidence::Low,
        }
    }

    fn push_handler_key(&mut self, handler_key: FunctionSymbolKey) {
        if !self
            .handler_keys
            .iter()
            .any(|existing| existing == &handler_key)
        {
            self.handler_keys.push(handler_key);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RouterSummary {
    id: String,
    package: String,
    module_path: Vec<String>,
    label: Option<String>,
    span: SourceSpan,
    operations: Vec<RouterOperation>,
    confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RouterOperation {
    Route(RouteCall),
    Nest(NestCall),
    Merge(MergeCall),
    Fallback(FallbackCall),
    RouteLayer(LayerCall),
    RouterLayer(LayerCall),
    State(StateCall),
    Unresolved(UnresolvedCall),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RouteCall {
    path: String,
    methods: Vec<MethodRouterCall>,
    span: SourceSpan,
    auth_markers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NestCall {
    prefix: String,
    router: RouterReference,
    span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MergeCall {
    router: RouterReference,
    span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FallbackCall {
    handler: Option<HandlerReference>,
    span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LayerCall {
    layer: String,
    span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StateCall {
    state: String,
    span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UnresolvedCall {
    kind: UnresolvedRouteReferenceKind,
    reference: String,
    span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RouterReference {
    summary: Option<Box<RouterSummary>>,
    reference: String,
    span: SourceSpan,
    confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MaterializedRoute {
    id: String,
    info: RouteInfo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MethodRouterCall {
    method: HttpMethod,
    handler: Option<HandlerReference>,
}

impl MethodRouterCall {
    fn handler_path(&self) -> &str {
        self.handler
            .as_ref()
            .map(|handler| handler.source_path.as_str())
            .unwrap_or("")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HandlerReference {
    display_name: String,
    source_path: String,
    segments: Vec<String>,
}

impl HandlerReference {
    fn from_expr(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::Group(group) => Self::from_expr(&group.expr),
            Expr::Paren(paren) => Self::from_expr(&paren.expr),
            Expr::Reference(reference) => Self::from_expr(&reference.expr),
            Expr::Path(path) => Self::from_expr_path(path),
            _ => None,
        }
    }

    fn from_expr_path(path: &ExprPath) -> Option<Self> {
        if path.qself.is_some() {
            return None;
        }
        let segments = path_segments(&path.path)?;
        let display_name = segments.last()?.clone();
        Some(Self {
            display_name,
            source_path: segments.join("::"),
            segments,
        })
    }

    fn is_bare(&self) -> bool {
        self.segments.len() == 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HandlerResolution {
    key: Option<FunctionSymbolKey>,
    qualified_path: Option<String>,
    confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSymbolIndex {
    symbols: Vec<FunctionSymbol>,
    imports: Vec<IndexedUseImport>,
}

impl FunctionSymbolIndex {
    fn new(source_index: &SourceIndex) -> Self {
        let symbols = source_index
            .files
            .iter()
            .flat_map(|file| {
                file.functions.iter().map(|function| {
                    let mut qualified_path = function.module_path.clone();
                    qualified_path.push(function.name.clone());
                    FunctionSymbol {
                        package: file.package.clone(),
                        qualified_path,
                        file: file.relative_path.clone(),
                        start_line: function.start_line,
                        name: function.name.clone(),
                    }
                })
            })
            .collect();
        let imports = source_index
            .files
            .iter()
            .flat_map(|file| {
                file.uses.iter().cloned().map(|import| IndexedUseImport {
                    package: file.package.clone(),
                    import,
                })
            })
            .collect();
        Self { symbols, imports }
    }

    fn resolve(
        &self,
        package: &str,
        current_module: &[String],
        handler: &HandlerReference,
    ) -> HandlerResolution {
        let matches = self.resolve_segments(package, current_module, &handler.segments);

        if matches.len() == 1 {
            let resolved = &matches[0];
            return HandlerResolution {
                key: Some(resolved.symbol.key()),
                qualified_path: Some(resolved.symbol.qualified_name()),
                confidence: resolved.confidence,
            };
        }

        if matches.is_empty() && handler.is_bare() {
            let mut bare_matches = Vec::new();
            for symbol in self
                .symbols
                .iter()
                .filter(|symbol| symbol.package == package && symbol.name == handler.display_name)
            {
                push_unique_symbol(&mut bare_matches, symbol);
            }

            if bare_matches.len() == 1 {
                let symbol = bare_matches[0];
                return HandlerResolution {
                    key: Some(symbol.key()),
                    qualified_path: Some(symbol.qualified_name()),
                    confidence: Confidence::Medium,
                };
            }
        }

        HandlerResolution {
            key: None,
            qualified_path: None,
            confidence: Confidence::Low,
        }
    }

    fn resolve_function_path(
        &self,
        package: &str,
        current_module: &[String],
        segments: &[String],
    ) -> Option<(String, Confidence)> {
        let matches = self.resolve_segments(package, current_module, segments);
        (matches.len() == 1).then(|| {
            let resolved = &matches[0];
            (resolved.symbol.qualified_name(), resolved.confidence)
        })
    }

    fn resolve_segments<'a>(
        &'a self,
        package: &str,
        current_module: &[String],
        segments: &[String],
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let mut matches = Vec::new();
        for candidate_path in candidate_paths(current_module, segments) {
            self.push_resolved_qualified_path(
                package,
                &candidate_path,
                Confidence::High,
                0,
                &mut matches,
            );
        }

        let Some(first) = segments.first() else {
            return matches;
        };

        for import in self.imports.iter().filter(|import| {
            import.package == package && import.import.module_path == current_module
        }) {
            if import.import.is_glob {
                if segments.len() == 1 {
                    let mut target = import.import.target.clone();
                    target.push(first.clone());
                    self.push_import_target(package, &import.import, &target, &mut matches);
                }
                continue;
            }

            if import.import.alias == first.as_str() {
                let mut target = import.import.target.clone();
                target.extend_from_slice(&segments[1..]);
                self.push_import_target(package, &import.import, &target, &mut matches);
            }
        }

        matches
    }

    fn push_import_target<'a>(
        &'a self,
        package: &str,
        import: &UseImport,
        target: &[String],
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        let confidence = if import.is_glob {
            Confidence::Medium
        } else {
            Confidence::High
        };
        for candidate_path in candidate_paths(&import.module_path, target) {
            self.push_resolved_qualified_path(package, &candidate_path, confidence, 0, matches);
        }
    }

    fn push_resolved_qualified_path<'a>(
        &'a self,
        package: &str,
        qualified_path: &[String],
        confidence: Confidence,
        depth: usize,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        if depth > 8 {
            return;
        }

        for symbol in self
            .symbols
            .iter()
            .filter(|symbol| symbol.package == package && symbol.qualified_path == qualified_path)
        {
            push_resolved_symbol(matches, symbol, confidence);
        }

        let Some((alias, module_path)) = qualified_path.split_last() else {
            return;
        };
        for import in self.imports.iter().filter(|import| {
            import.package == package
                && import.import.is_public
                && !import.import.is_glob
                && import.import.module_path == module_path
                && import.import.alias == alias.as_str()
        }) {
            for target in candidate_paths(&import.import.module_path, &import.import.target) {
                self.push_resolved_qualified_path(package, &target, confidence, depth + 1, matches);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexedUseImport {
    package: String,
    import: UseImport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolvedFunctionSymbol<'a> {
    symbol: &'a FunctionSymbol,
    confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSymbol {
    package: String,
    qualified_path: Vec<String>,
    file: Utf8PathBuf,
    start_line: usize,
    name: String,
}

impl FunctionSymbol {
    fn key(&self) -> FunctionSymbolKey {
        FunctionSymbolKey {
            package: self.package.clone(),
            file: self.file.clone(),
            start_line: self.start_line,
            name: self.name.clone(),
        }
    }

    fn qualified_name(&self) -> String {
        self.qualified_path.join("::")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSymbolKey {
    package: String,
    file: Utf8PathBuf,
    start_line: usize,
    name: String,
}

fn push_unique_symbol<'a>(symbols: &mut Vec<&'a FunctionSymbol>, symbol: &'a FunctionSymbol) {
    if !symbols.iter().any(|existing| same_symbol(existing, symbol)) {
        symbols.push(symbol);
    }
}

fn push_resolved_symbol<'a>(
    symbols: &mut Vec<ResolvedFunctionSymbol<'a>>,
    symbol: &'a FunctionSymbol,
    confidence: Confidence,
) {
    if let Some(existing) = symbols
        .iter_mut()
        .find(|existing| same_symbol(existing.symbol, symbol))
    {
        if confidence > existing.confidence {
            existing.confidence = confidence;
        }
    } else {
        symbols.push(ResolvedFunctionSymbol { symbol, confidence });
    }
}

fn same_symbol(left: &FunctionSymbol, right: &FunctionSymbol) -> bool {
    left.package == right.package
        && left.file == right.file
        && left.start_line == right.start_line
        && left.name == right.name
}

fn pat_ident(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Ident(ident) => Some(ident.ident.to_string()),
        Pat::Type(typed) => pat_ident(&typed.pat),
        _ => None,
    }
}

fn expr_path_ident(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Path(path) => {
            let segments = path_segments(&path.path)?;
            (segments.len() == 1).then(|| segments[0].clone())
        }
        Expr::Paren(paren) => expr_path_ident(&paren.expr),
        Expr::Group(group) => expr_path_ident(&group.expr),
        _ => None,
    }
}

fn is_router_new_call(call: &ExprCall) -> bool {
    if !call.args.is_empty() {
        return false;
    }
    let Expr::Path(function) = call.func.as_ref() else {
        return false;
    };
    let Some(segments) = path_segments(&function.path) else {
        return false;
    };
    segments.windows(2).any(|window| {
        window.first().is_some_and(|segment| segment == "Router")
            && window.get(1).is_some_and(|segment| segment == "new")
    })
}

fn route_path_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(path) => Some(path.value()),
            _ => None,
        },
        Expr::Group(group) => route_path_literal(&group.expr),
        Expr::Paren(paren) => route_path_literal(&paren.expr),
        _ => None,
    }
}

fn method_router_calls(expr: &Expr) -> Vec<MethodRouterCall> {
    match expr {
        Expr::Call(call) => method_router_function_call(call).into_iter().collect(),
        Expr::MethodCall(method_call) => {
            let mut calls = method_router_calls(&method_call.receiver);
            if let Some(method) = http_method_ident(&method_call.method) {
                calls.push(MethodRouterCall {
                    method,
                    handler: method_call
                        .args
                        .iter()
                        .next()
                        .and_then(HandlerReference::from_expr),
                });
            }
            calls
        }
        Expr::Group(group) => method_router_calls(&group.expr),
        Expr::Paren(paren) => method_router_calls(&paren.expr),
        _ => Vec::new(),
    }
}

fn method_router_function_call(call: &ExprCall) -> Option<MethodRouterCall> {
    let Expr::Path(function) = call.func.as_ref() else {
        return None;
    };
    let method = http_method_ident(&function.path.segments.last()?.ident)?;
    Some(MethodRouterCall {
        method,
        handler: call
            .args
            .iter()
            .next()
            .and_then(HandlerReference::from_expr),
    })
}

fn http_method_ident(ident: &proc_macro2::Ident) -> Option<HttpMethod> {
    if ident == "get" {
        Some(HttpMethod::Get)
    } else if ident == "post" {
        Some(HttpMethod::Post)
    } else if ident == "put" {
        Some(HttpMethod::Put)
    } else if ident == "patch" {
        Some(HttpMethod::Patch)
    } else if ident == "delete" {
        Some(HttpMethod::Delete)
    } else if ident == "head" {
        Some(HttpMethod::Head)
    } else if ident == "options" {
        Some(HttpMethod::Options)
    } else if ident == "trace" {
        Some(HttpMethod::Trace)
    } else if ident == "any" {
        Some(HttpMethod::Any)
    } else {
        None
    }
}

fn path_segments(path: &Path) -> Option<Vec<String>> {
    let segments = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>();
    (!segments.is_empty()).then_some(segments)
}

fn candidate_paths(current_module: &[String], segments: &[String]) -> Vec<Vec<String>> {
    let Some(first) = segments.first() else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    match first.as_str() {
        "crate" => push_non_empty_path(&mut candidates, &segments[1..]),
        "self" => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(&segments[1..]);
            push_non_empty_path(&mut candidates, &path);
        }
        "super" => {
            let mut path = current_module.to_vec();
            let mut index = 0;
            while segments
                .get(index)
                .is_some_and(|segment| segment == "super")
            {
                path.pop();
                index += 1;
            }
            path.extend_from_slice(&segments[index..]);
            push_non_empty_path(&mut candidates, &path);
        }
        _ if segments.len() == 1 => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &path);
        }
        _ => {
            let mut local_path = current_module.to_vec();
            local_path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &local_path);
            push_non_empty_path(&mut candidates, segments);
        }
    }

    candidates.dedup();
    candidates
}

fn push_non_empty_path(paths: &mut Vec<Vec<String>>, path: &[String]) {
    if !path.is_empty() {
        paths.push(path.to_vec());
    }
}

fn qualified_function_key(module_path: &[String], function_name: &str) -> String {
    let mut path = module_path.to_vec();
    path.push(function_name.to_string());
    qualified_path_key(&path)
}

fn qualified_path_key(path: &[String]) -> String {
    path.join("::")
}

fn auth_markers(arguments: &str, config: &DoctorConfig) -> Vec<String> {
    config
        .detect
        .auth_extractors
        .iter()
        .chain(config.detect.auth_middleware.iter())
        .filter(|marker| arguments.contains(marker.as_str()))
        .cloned()
        .collect()
}

fn method_span(file: &SourceFile, method_call: &ExprMethodCall) -> SourceSpan {
    let start = span_start(method_call.method.span());
    file.span_at(start.line, start.column + 1)
}

fn router_id(file: &SourceFile, span: &SourceSpan) -> String {
    format!(
        "{}:{}:{}:{}",
        file.package, file.relative_path, span.line, span.column
    )
}

fn expr_reference(expr: &Expr, source: &str) -> String {
    match expr {
        Expr::Path(path) => path_segments(&path.path)
            .map(|segments| segments.join("::"))
            .unwrap_or_else(|| span_snippet(source, expr.span()).trim().to_string()),
        Expr::Call(call) => {
            let snippet = span_snippet(source, call.span()).trim().to_string();
            if snippet.is_empty() {
                "call expression".to_string()
            } else {
                snippet
            }
        }
        _ => {
            let snippet = span_snippet(source, expr.span()).trim().to_string();
            if snippet.is_empty() {
                "expression".to_string()
            } else {
                snippet
            }
        }
    }
}

fn join_paths(prefix: &str, path: &str) -> String {
    let normalized_prefix = normalize_path(prefix);
    let normalized_path = normalize_path(path);
    if normalized_prefix == "/" {
        return normalized_path;
    }
    if normalized_path == "/" {
        return normalized_prefix;
    }
    format!(
        "{}/{}",
        normalized_prefix.trim_end_matches('/'),
        normalized_path.trim_start_matches('/')
    )
}

fn normalize_path(path: &str) -> String {
    if path.is_empty() {
        return "/".to_string();
    }
    let mut normalized = path.to_string();
    if !normalized.starts_with('/') {
        normalized.insert(0, '/');
    }
    while normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    normalized
}

fn min_confidence(left: Confidence, right: Confidence) -> Confidence {
    if left <= right {
        left
    } else {
        right
    }
}

fn push_unique_string(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

fn span_start(span: Span) -> proc_macro2::LineColumn {
    span.start()
}

fn span_snippet(text: &str, span: Span) -> String {
    let start = span.start();
    let end = span.end();
    if start.line == 0 || end.line == 0 || end.line < start.line {
        return String::new();
    }

    if start.line == end.line {
        return text
            .lines()
            .nth(start.line - 1)
            .and_then(|line| line.get(start.column..end.column))
            .unwrap_or_default()
            .to_string();
    }

    let mut lines = Vec::new();
    for line_number in start.line..=end.line {
        let Some(line) = text.lines().nth(line_number - 1) else {
            continue;
        };
        let segment = if line_number == start.line {
            line.get(start.column..).unwrap_or_default()
        } else if line_number == end.line {
            line.get(..end.column).unwrap_or_default()
        } else {
            line
        };
        lines.push(segment);
    }
    lines.join("\n")
}

/// Canonicalize an Axum route path for duplicate detection.
#[must_use]
pub fn canonicalize_route(path: &str) -> String {
    let mut normalized = String::new();
    let mut previous_slash = false;
    for character in path.chars() {
        if character == '/' {
            if !previous_slash {
                normalized.push(character);
            }
            previous_slash = true;
        } else {
            normalized.push(character);
            previous_slash = false;
        }
    }

    if normalized.is_empty() {
        normalized.push('/');
    }

    normalized
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                if segment.starts_with("{*") {
                    "{*}".to_string()
                } else {
                    "{}".to_string()
                }
            } else if segment.starts_with(':') {
                "{}".to_string()
            } else if segment.starts_with('*') {
                "{*}".to_string()
            } else {
                segment.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::{canonicalize_route, join_paths};

    #[test]
    fn canonicalizes_named_captures() {
        assert_eq!(canonicalize_route("/users/{id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/{user_id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/:id"), "/users/{}");
        assert_eq!(canonicalize_route("/files/{*path}"), "/files/{*}");
        assert_eq!(canonicalize_route("/files/*path"), "/files/{*}");
    }

    #[test]
    fn joins_nested_route_paths() {
        assert_eq!(join_paths("/api", "/users"), "/api/users");
        assert_eq!(join_paths("/api/", "/users/"), "/api/users");
        assert_eq!(join_paths("/", "/health"), "/health");
        assert_eq!(join_paths("/api", "/"), "/api");
    }
}
