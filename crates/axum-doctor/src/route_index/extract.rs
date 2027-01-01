use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use proc_macro2::{LineColumn, Span};
use syn::spanned::Spanned;
use syn::{Block, Expr, ExprCall, ExprMethodCall, ExprPath, Item, ItemFn, Path, Stmt};

use crate::config::DoctorConfig;
use crate::model::{
    Confidence, HttpMethod, RouteInfo, SourceFile, SourceSpan, UnresolvedRouteReferenceKind,
};
use crate::source_index::{function_start, production_args};

use super::bindings::{binding_uses, BindingFlow, UnfollowedCode};
use super::materialize::TopologyMaterializer;
use super::model::{
    CloneSource, ExtractedTopology, FallbackCall, FileId, FunctionSymbolKey, HandlerReference,
    LayerCall, MergeCall, MethodRouterCall, NestCall, RouteCall, RouterCall, RouterOperation,
    RouterReference, RouterSummary, Scope, StateCall, UnresolvedCall,
};
use super::paths::{
    auth_markers, expr_path_ident, expr_reference, is_router_constructor, method_router_calls,
    method_span, path_segments, registers_routes_macro, rooted_segments, route_path_literal,
    router_binding, router_id, span_start,
};
use super::served::served_routers;
use super::symbols::FunctionSymbolIndex;

pub(super) fn extract_topology(
    files: &[&SourceFile],
    config: &DoctorConfig,
    symbols: &FunctionSymbolIndex,
) -> ExtractedTopology {
    let mut collector = RouteCollector {
        files,
        config,
        symbols,
        pending: BTreeMap::new(),
        router_extensions: BTreeMap::new(),
        factories: BTreeMap::new(),
        candidate_roots: BTreeMap::new(),
        referenced_router_ids: BTreeSet::new(),
    };
    let mut order = Vec::new();
    for (index, file) in files.iter().enumerate() {
        if let Some(parsed) = file.parsed() {
            let mut module_path = file.module_path.clone();
            collector.index_items(FileId(index), &parsed.items, &mut module_path, &mut order);
        }
    }
    for key in order {
        collector.collect_function(&key);
    }
    collector.into_topology()
}

struct RouterFunction<'a> {
    file: FileId,
    module_path: Vec<String>,
    function: &'a ItemFn,
}

struct RouteCollector<'a> {
    files: &'a [&'a SourceFile],
    config: &'a DoctorConfig,
    symbols: &'a FunctionSymbolIndex,
    pending: BTreeMap<FunctionSymbolKey, RouterFunction<'a>>,
    router_extensions: BTreeMap<(FileId, Vec<String>), BTreeSet<String>>,
    factories: BTreeMap<FunctionSymbolKey, RouterSummary>,
    candidate_roots: BTreeMap<FileId, Vec<RouterSummary>>,
    referenced_router_ids: BTreeSet<String>,
}

impl<'a> RouteCollector<'a> {
    fn index_items(
        &mut self,
        file_id: FileId,
        items: &'a [Item],
        module_path: &mut Vec<String>,
        order: &mut Vec<FunctionSymbolKey>,
    ) {
        let file = self.files[file_id.0];
        for item in items {
            match item {
                Item::Fn(function) if !file.test_code.contains(function.sig.ident.span()) => {
                    let key = FunctionSymbolKey::new(file, function_start(function).start());
                    order.push(key.clone());
                    self.pending.insert(
                        key,
                        RouterFunction {
                            file: file_id,
                            module_path: module_path.clone(),
                            function,
                        },
                    );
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
                        .entry((file_id, module_path.clone()))
                        .or_default();
                    for member in &item.items {
                        let syn::ImplItem::Fn(method) = member else {
                            continue;
                        };
                        if !file.test_code.contains(method.sig.ident.span()) {
                            methods.insert(method.sig.ident.to_string());
                        }
                    }
                }
                Item::Mod(module) if !file.test_code.contains(module.ident.span()) => {
                    let Some((_, items)) = &module.content else {
                        continue;
                    };
                    module_path.push(module.ident.to_string());
                    self.index_items(file_id, items, module_path, order);
                    module_path.pop();
                }
                _ => {}
            }
        }
    }

    fn collect_function(&mut self, key: &FunctionSymbolKey) {
        let Some(RouterFunction {
            file: file_id,
            module_path,
            function,
        }) = self.pending.remove(key)
        else {
            return;
        };
        let file = self.files[file_id.0];
        let mut analyzer = FunctionRouteAnalyzer {
            file,
            file_id,
            config: self.config,
            scope: Scope::new(file, module_path, function),
            collector: self,
            env: BTreeMap::new(),
            flows: BTreeMap::new(),
            unfollowed_returns: Vec::new(),
            served: Vec::new(),
            candidate_roots: Vec::new(),
            return_summary: None,
        };
        analyzer.analyze_body(&function.block);
        let FunctionRouteAnalyzer {
            candidate_roots,
            return_summary,
            ..
        } = analyzer;
        if let Some(summary) = return_summary {
            self.factories.insert(key.clone(), summary);
        }
        self.candidate_roots
            .entry(file_id)
            .or_default()
            .extend(candidate_roots);
    }

    fn resolve_router(&mut self, scope: &Scope, path: &Path) -> Option<RouterSummary> {
        let key = self
            .symbols
            .resolve_factory(scope, &rooted_segments(path))?;
        self.collect_function(&key);
        self.factories.get(&key).cloned()
    }

    fn into_topology(self) -> ExtractedTopology {
        let mut materializer = TopologyMaterializer {
            symbols: self.symbols,
            files: self.files,
            routes: Vec::new(),
            routers: Vec::new(),
            unresolved_references: Vec::new(),
            handler_keys: BTreeSet::new(),
        };

        let mut roots = BTreeMap::<String, Vec<RouterSummary>>::new();
        for root in self.candidate_roots.into_values().flatten() {
            if self.referenced_router_ids.contains(&root.id) {
                continue;
            }
            let related = roots.entry(root.origin.clone()).or_default();
            if related
                .iter()
                .any(|other| other.id == root.id || other.operations == root.operations)
            {
                continue;
            }
            materializer.materialize_root(&root);
            related.push(root);
        }

        let mut seen = BTreeSet::new();
        materializer.unresolved_references.retain(|reference| {
            let SourceSpan { file, line, column } = &reference.span;
            seen.insert((reference.package.clone(), file.clone(), *line, *column))
        });
        ExtractedTopology {
            routes: merge_file_views(self.files, materializer.routes),
            routers: materializer.routers,
            unresolved_references: materializer.unresolved_references,
            handler_keys: materializer.handler_keys,
        }
    }
}

fn merge_file_views(files: &[&SourceFile], routes: Vec<(FileId, RouteInfo)>) -> Vec<RouteInfo> {
    let mut merged = Vec::<RouteInfo>::with_capacity(routes.len());
    let mut by_position = BTreeMap::<_, Vec<(FileId, usize)>>::new();
    for (file, route) in routes {
        let SourceFile {
            package,
            scanned_path,
            ..
        } = files[file.0];
        let listed = by_position
            .entry((package, scanned_path, route.span.line, route.span.column))
            .or_default();
        let repeated = listed.iter().any(|(other_file, index)| {
            let other = &merged[*index];
            *other_file != file
                && route.method == other.method
                && route.path == other.path
                && route.handler_qualified_path == other.handler_qualified_path
                && route.auth_markers == other.auth_markers
                && route.confidence == other.confidence
                && route.layers == other.layers
                && route.state == other.state
        });
        if !repeated {
            listed.push((file, merged.len()));
            merged.push(route);
        }
    }
    merged
}

struct FunctionRouteAnalyzer<'a, 'file> {
    file: &'file SourceFile,
    file_id: FileId,
    config: &'file DoctorConfig,
    scope: Scope,
    collector: &'a mut RouteCollector<'file>,
    env: BTreeMap<String, RouterSummary>,
    flows: BTreeMap<String, BindingFlow>,
    unfollowed_returns: Vec<RouterCall>,
    served: Vec<(RouterSummary, Range<LineColumn>)>,
    candidate_roots: Vec<RouterSummary>,
    return_summary: Option<RouterSummary>,
}

impl FunctionRouteAnalyzer<'_, '_> {
    fn analyze_body(&mut self, body: &Block) {
        for statement in &body.stmts {
            if self.file.test_code.contains(statement.span()) {
                continue;
            }
            self.follow_served_routers(statement);
            let followed = match statement {
                Stmt::Local(local) => self.analyze_local(local),
                Stmt::Expr(expr, semicolon) => {
                    self.analyze_expression_statement(expr, semicolon.is_none())
                }
                Stmt::Item(_) => true,
                Stmt::Macro(_) => false,
            };
            if !followed {
                self.record_unfollowed_code(statement);
            }
            if let Stmt::Local(local) = statement {
                self.scope.bind_pattern(&local.pat);
            }
        }

        let uses = binding_uses(body, &self.file.test_code);
        let positions = |name: &str| uses.get(name).map(Vec::as_slice).unwrap_or_default();
        let mut routers = std::mem::take(&mut self.env);
        while let Some((name, source)) = routers.iter().find_map(|(name, summary)| {
            let source = summary.plain_clone_of.clone()?;
            self.flows[name]
                .is_unused(positions(name))
                .then(|| (name.clone(), source))
        }) {
            routers.remove(&name);
            if let Some(flow) = self.flows.get_mut(&source.binding) {
                flow.discard_clone(source.cloned_at);
            }
        }
        for (name, summary) in routers {
            if !self.flows[&name].only_forwarded(positions(&name)) {
                self.push_candidate_root(summary);
            }
        }
        for (summary, router) in std::mem::take(&mut self.served) {
            self.push_served_root(summary, router.start);
        }
    }

    fn follow_served_routers(&mut self, statement: &Stmt) {
        for served in served_routers(statement, self.file, &self.scope) {
            let nested = &served.scope.blocks[self.scope.blocks.len()..];
            let mut env = self.env.clone();
            env.retain(|name, _| !nested.iter().any(|block| block.binds_value(name)));
            let outer_env = std::mem::replace(&mut self.env, env);
            let outer_scope = std::mem::replace(&mut self.scope, served.scope);
            let summary = self.router_from_expr(&served.router);
            self.scope = outer_scope;
            self.env = outer_env;
            if let Some(summary) = summary {
                let span = served.router.span();
                self.served.push((summary, span.start()..span.end()));
            }
        }
    }

    fn push_served_root(&mut self, mut summary: RouterSummary, start: LineColumn) {
        let mounted = self.collector.referenced_router_ids.contains(&summary.id);
        if mounted
            || self
                .candidate_roots
                .iter()
                .any(|root| root.id == summary.id && root.operations != summary.operations)
        {
            summary.span = self.file.span_at(start.line, start.column + 1);
            summary.id = router_id(self.file, &summary.span);
        }
        self.candidate_roots.push(summary);
    }

    fn record_unfollowed_code(&mut self, statement: &Stmt) {
        let code = UnfollowedCode::new(statement);
        for (name, call) in code.binding_calls {
            let position = call.method.span().start();
            if self
                .served
                .iter()
                .any(|(_, router)| router.contains(&position))
            {
                continue;
            }
            if self.env.contains_key(&name) && !self.file.test_code.contains(call.span()) {
                let unresolved = self.unfollowed_registration(call);
                if let Some(router) = self.env.get_mut(&name) {
                    router.operations.extend(unresolved);
                }
            }
        }
        for returned in code.returns {
            if !self.file.test_code.contains(returned.span()) && !is_err(returned) {
                let start = span_start(returned.span());
                let unresolved = self.unfollowed_call(
                    UnresolvedRouteReferenceKind::Router,
                    compact_reference(returned, self.file),
                    self.file.span_at(start.line, start.column + 1),
                );
                self.unfollowed_returns.push(unresolved);
            }
        }
    }

    fn unfollowed_registration(&mut self, call: &ExprMethodCall) -> Option<RouterCall> {
        let kind = match call.method.to_string().as_str() {
            "nest" => UnresolvedRouteReferenceKind::Nest,
            "merge" => UnresolvedRouteReferenceKind::Merge,
            _ => {
                let mut operations = Vec::new();
                self.append_method_call(&mut operations, call);
                return operations
                    .into_iter()
                    .find_map(|operation| match operation {
                        RouterOperation::Route(route) => Some(self.unfollowed_call(
                            UnresolvedRouteReferenceKind::Route,
                            format!("{:?}", route.path),
                            route.span.clone(),
                        )),
                        RouterOperation::Unresolved(call) => {
                            Some(self.unfollowed_call(call.kind, call.reference, call.span))
                        }
                        _ => None,
                    });
            }
        };
        let router = production_args(&call.args, &self.file.test_code).last()?;
        Some(self.unfollowed_call(
            kind,
            compact_reference(router, self.file),
            method_span(self.file, call),
        ))
    }

    fn unfollowed_call(
        &self,
        kind: UnresolvedRouteReferenceKind,
        reference: String,
        span: SourceSpan,
    ) -> RouterCall {
        RouterCall {
            file: self.file_id,
            operation: RouterOperation::Unresolved(UnresolvedCall {
                kind,
                reference,
                span,
                known_registrations: 0,
            }),
        }
    }

    fn analyze_local(&mut self, local: &syn::Local) -> bool {
        let Some(init) = &local.init else {
            return true;
        };
        let Some(name) = router_binding(&local.pat, &init.expr) else {
            return false;
        };
        self.bind_router(name, &init.expr)
    }

    fn bind_router(&mut self, name: String, value: &Expr) -> bool {
        let (receiver, calls) = method_chain(value);
        if self.env.contains_key(&name) && expr_path_ident(receiver).as_ref() == Some(&name) {
            let operations = self.router_operations(calls);
            self.mark_assigned(&name, value);
            if let Some(summary) = self.env.get_mut(&name) {
                summary.plain_clone_of = None;
                summary.operations.extend(operations);
            }
            return true;
        }

        let Some(mut summary) = self.router_from_expr(value) else {
            return false;
        };
        summary.label = Some(name.clone());
        self.mark_assigned(&name, value);
        self.env.insert(name, summary);
        true
    }

    fn mark_assigned(&mut self, name: &str, value: &Expr) {
        let flow = BindingFlow::assigned_at(value.span().end());
        self.flows.insert(name.to_owned(), flow);
    }

    fn analyze_expression_statement(&mut self, expr: &Expr, is_tail_expression: bool) -> bool {
        if let Expr::Assign(assign) = expr {
            let Some(name) = expr_path_ident(&assign.left) else {
                return false;
            };
            return self.bind_router(name, &assign.right);
        }

        let returned = match expr {
            Expr::Return(ret) => ret.expr.as_deref(),
            _ if is_tail_expression => Some(expr),
            _ => None,
        };
        let Some(returned) = returned else {
            return false;
        };
        let inner = ok_argument(returned, self.file);
        let Some(mut summary) = self.router_from_expr(inner.unwrap_or(returned)) else {
            return false;
        };
        summary.operations.append(&mut self.unfollowed_returns);
        if inner.is_none() {
            self.return_summary = Some(summary.clone());
        }
        self.push_candidate_root(summary);
        true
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
                let clone = calls
                    .last()
                    .filter(|call| call.method == "clone" && call.args.is_empty())
                    .zip(expr_path_ident(receiver));
                summary.plain_clone_of = None;
                if let Some((call, source)) = clone {
                    summary.plain_clone_of = (calls.len() == 1).then(|| CloneSource {
                        binding: source,
                        cloned_at: call.method.span().start(),
                    });
                    summary.span = method_span(self.file, call);
                    summary.id = router_id(self.file, &summary.span);
                    summary.file = self.file_id;
                }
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
                let (_, preceding) = block.block.stmts.split_last()?;
                for statement in preceding {
                    self.record_unfollowed_code(statement);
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
            let name = segments.first()?;
            let summary = self.env.get(name).cloned()?;
            if let Some(flow) = self.flows.get_mut(name) {
                flow.forward();
            }
            return Some(summary);
        }

        self.collector.resolve_router(&self.scope, &path.path)
    }

    fn router_from_function_call(&mut self, call: &ExprCall) -> Option<RouterSummary> {
        let Expr::Path(function) = call.func.as_ref() else {
            return None;
        };
        let mut summary = self.collector.resolve_router(&self.scope, &function.path)?;
        self.collector.referenced_router_ids.insert(summary.id);
        let start = span_start(call.span());
        summary.span = self.file.span_at(start.line, start.column + 1);
        summary.id = router_id(self.file, &summary.span);
        summary.file = self.file_id;
        summary.plain_clone_of = None;
        Some(summary)
    }

    fn new_router_summary(&self, span: Span, initial_confidence: Confidence) -> RouterSummary {
        let start = span_start(span);
        let source_span = self.file.span_at(start.line, start.column + 1);
        let id = router_id(self.file, &source_span);
        RouterSummary {
            id: id.clone(),
            origin: id,
            plain_clone_of: None,
            file: self.file_id,
            label: None,
            span: source_span,
            operations: Vec::new(),
            initial_confidence,
        }
    }

    fn router_operations(&mut self, calls: Vec<&ExprMethodCall>) -> Vec<RouterCall> {
        let mut operations = Vec::new();
        for call in calls.into_iter().rev() {
            self.append_method_call(&mut operations, call);
        }
        operations
            .into_iter()
            .map(|operation| RouterCall {
                file: self.file_id,
                operation,
            })
            .collect()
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
                .get(&(self.file_id, self.scope.module_path.clone()))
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

fn is_err(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(call)
        if matches!(call.func.as_ref(), Expr::Path(path) if path.path.is_ident("Err")))
}

fn compact_reference(expr: &Expr, file: &SourceFile) -> String {
    expr_reference(expr, file)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn method_chain(mut expr: &Expr) -> (&Expr, Vec<&ExprMethodCall>) {
    let mut calls = Vec::new();
    while let Expr::MethodCall(call) = expr {
        calls.push(call);
        expr = &call.receiver;
    }
    (expr, calls)
}
