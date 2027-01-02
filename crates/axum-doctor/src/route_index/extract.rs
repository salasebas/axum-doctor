use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use proc_macro2::{LineColumn, Span};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, Expr, ExprCall, ExprMethodCall, ExprPath, Item, ItemFn, Pat, Path, Stmt};
use web_doctor_core::rust_rules::is_conditional_statement;

use crate::config::DoctorConfig;
use crate::model::{
    Confidence, HttpMethod, RouteInfo, SourceFile, SourceSpan, UnresolvedRouteReferenceKind,
};
use crate::source_index::{function_start, production_args};

use super::bindings::{binding_uses, BindingFlow, UnfollowedCode};
use super::blocks::{BlockRole, RouterBinding, RouterBlock};
use super::materialize::TopologyMaterializer;
use super::model::{
    CloneSource, ExtractedTopology, FallbackCall, FileId, FunctionSymbolKey, HandlerReference,
    LayerCall, MergeCall, MethodRouterCall, NestCall, RouteCall, RouterCall, RouterOperation,
    RouterReference, RouterSummary, Scope, ServiceCall, StateCall, UnresolvedCall,
};
use super::paths::{
    auth_markers, expr_path_ident, expr_reference, is_router_constructor, method_router_calls,
    method_span, path_segments, registers_routes_macro, rooted_segments, route_path_literal,
    router_binding, router_id, span_start,
};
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
            scope_end: function.block.brace_token.span.close().end(),
            blocks: Vec::new(),
            uses: binding_uses(&function.block, &file.test_code),
            analyzed_blocks: BTreeSet::new(),
            returns_from_function: true,
            pending_binding: None,
            unfollowed_returns: Vec::new(),
            served: Vec::new(),
            candidate_roots: Vec::new(),
            return_summary: None,
            conditional: false,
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
            registrations: Vec::new(),
            build_panics: Vec::new(),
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
            registrations: materializer.registrations,
            build_panics: materializer.build_panics,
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

enum PendingBinding {
    New(String, RouterBinding),
    Extended(String, BindingFlow, Vec<RouterCall>),
}

pub(super) struct FunctionRouteAnalyzer<'a, 'file> {
    pub(super) file: &'file SourceFile,
    file_id: FileId,
    config: &'file DoctorConfig,
    pub(super) scope: Scope,
    pub(super) scope_end: LineColumn,
    collector: &'a mut RouteCollector<'file>,
    pub(super) blocks: Vec<RouterBlock>,
    pub(super) uses: BTreeMap<String, Vec<LineColumn>>,
    pub(super) analyzed_blocks: BTreeSet<LineColumn>,
    pub(super) returns_from_function: bool,
    pending_binding: Option<PendingBinding>,
    unfollowed_returns: Vec<RouterCall>,
    served: Vec<(RouterSummary, Range<LineColumn>)>,
    candidate_roots: Vec<RouterSummary>,
    return_summary: Option<RouterSummary>,
    conditional: bool,
}

impl FunctionRouteAnalyzer<'_, '_> {
    fn analyze_body(&mut self, body: &Block) {
        self.analyze_block(body, BlockRole::FunctionBody);
        for (summary, router) in std::mem::take(&mut self.served) {
            self.push_served_root(summary, router.start);
        }
    }

    pub(super) fn analyze_statement(&mut self, statement: &Stmt) {
        let outer = self.conditional;
        self.conditional |= is_conditional_statement(statement);
        self.follow_statement(statement);
        self.conditional = outer;
    }

    fn follow_statement(&mut self, statement: &Stmt) {
        let followed = match statement {
            Stmt::Local(local) => self.analyze_local(local),
            Stmt::Expr(expr, semicolon) => {
                self.analyze_expression_statement(expr, semicolon.is_none())
            }
            Stmt::Item(_) => true,
            Stmt::Macro(_) => false,
        };
        let binding = self.pending_binding.take();
        self.visit_stmt(statement);
        if let Some(binding) = binding {
            self.install_binding(binding);
        }
        if !followed {
            self.record_unfollowed_code(statement);
        }
        if let Stmt::Local(local) = statement {
            let alias = function_alias(local, &self.scope);
            self.bind_pattern(&local.pat, local.span().end());
            if let Some((name, target)) = alias {
                self.scope.bind_alias(name, target);
            }
        }
    }

    pub(super) fn follow_served_router(&mut self, router: &Expr) {
        if let Some(summary) = self.router_from_expr(router) {
            let span = router.span();
            self.served.push((summary, span.start()..span.end()));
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
            let Some(depth) = self.visible_router(&name) else {
                continue;
            };
            if self.blocks[depth].routers[&name]
                .flow
                .is_hidden_at(position)
                || self.file.test_code.contains_node(call)
            {
                continue;
            }
            let unresolved = self.unfollowed_registration(call);
            if let Some(router) = self.blocks[depth].routers.get_mut(&name) {
                router.summary.operations.extend(unresolved);
            }
        }
        if !self.returns_from_function {
            return;
        }
        for returned in code.returns {
            if !self.file.test_code.contains_node(returned) && !is_err(returned) {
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
            "reset_fallback" => return Some(self.router_call(RouterOperation::ResetFallback)),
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
        if self.uses_only_nested_routers(router) {
            self.router_from_expr(router);
        }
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
        self.router_call(RouterOperation::Unresolved(UnresolvedCall {
            kind,
            reference,
            span,
            known_registrations: 0,
        }))
    }

    fn router_call(&self, operation: RouterOperation) -> RouterCall {
        RouterCall {
            file: self.file_id,
            conditional: self.conditional,
            operation,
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

    fn install_binding(&mut self, binding: PendingBinding) {
        let depth = self.blocks.len() - 1;
        let routers = &mut self.blocks[depth].routers;
        match binding {
            PendingBinding::New(name, router) => {
                routers.insert(name, router);
            }
            PendingBinding::Extended(name, flow, operations) => {
                if let Some(router) = routers.get_mut(&name) {
                    router.flow = flow;
                    router.summary.plain_clone_of = None;
                    router.summary.operations.extend(operations);
                }
            }
        }
    }

    fn bind_router(&mut self, name: String, value: &Expr) -> bool {
        let depth = self.blocks.len() - 1;
        let flow = BindingFlow::assigned_at(value.span().end());
        let (receiver, calls) = method_chain(value);
        if self.blocks[depth].routers.contains_key(&name)
            && expr_path_ident(receiver).as_ref() == Some(&name)
        {
            let operations = self.router_operations(calls);
            self.pending_binding = Some(PendingBinding::Extended(name, flow, operations));
            return true;
        }

        let Some(mut summary) = self.router_from_expr(value) else {
            return false;
        };
        let continues_outer_router = self.blocks[..depth]
            .iter()
            .flat_map(|block| block.routers.values())
            .any(|router| router.summary.id == summary.id);
        if continues_outer_router {
            let start = span_start(value.span());
            summary.span = self.file.span_at(start.line, start.column + 1);
            summary.id = router_id(self.file, &summary.span);
        }
        summary = summary.conditional_if(self.conditional);
        summary.label = Some(name.clone());
        self.pending_binding = Some(PendingBinding::New(name, RouterBinding { summary, flow }));
        true
    }

    fn analyze_expression_statement(&mut self, expr: &Expr, is_tail_expression: bool) -> bool {
        let depth = self.blocks.len() - 1;
        let role = self.blocks[depth].role;
        if let Expr::Assign(assign) = expr {
            let Some(name) = expr_path_ident(&assign.left) else {
                return false;
            };
            let binds_here = role == BlockRole::FunctionBody
                || self
                    .scope
                    .blocks
                    .last()
                    .is_some_and(|scope| scope.binds_value(&name));
            return binds_here && self.bind_router(name, &assign.right);
        }

        let returned = match expr {
            Expr::Return(ret) => ret.expr.as_deref(),
            _ if is_tail_expression => Some(expr),
            _ => None,
        };
        let Some(returned) = returned else {
            return false;
        };
        let is_return = matches!(expr, Expr::Return(_));
        match role {
            BlockRole::RouterValue if !is_return => {
                let value = self.router_from_expr(returned);
                let followed = value.is_some();
                self.blocks[depth].value = value;
                return followed;
            }
            BlockRole::RouterValue | BlockRole::Nested | BlockRole::MountedRouter => {
                return self.follow_escaping_router(returned) && !is_return;
            }
            BlockRole::FunctionBody => {}
        }
        let inner = ok_argument(returned, self.file);
        let Some(mut summary) = self.router_from_expr(inner.unwrap_or(returned)) else {
            return false;
        };
        summary.operations.append(&mut self.unfollowed_returns);
        if inner.is_none() {
            let is_alternative = self.conditional || self.return_summary.is_some();
            self.return_summary = Some(summary.clone().conditional_if(is_alternative));
        }
        self.push_candidate_root(summary);
        true
    }

    pub(super) fn push_candidate_root(&mut self, summary: RouterSummary) {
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

    pub(super) fn router_from_expr(&mut self, expr: &Expr) -> Option<RouterSummary> {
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
                    .zip(expr_path_ident(receiver))
                    .and_then(|(call, source)| {
                        let block = self.visible_router(&source)?;
                        Some((call, block, source))
                    });
                summary.plain_clone_of = None;
                if let Some((call, block, source)) = clone {
                    summary.plain_clone_of = (calls.len() == 1).then(|| CloneSource {
                        block,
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
            Expr::Block(block) => self.analyze_nested_block(&block.block, BlockRole::RouterValue),
            _ => None,
        }
    }

    fn router_from_path(&mut self, path: &ExprPath) -> Option<RouterSummary> {
        let segments = path_segments(&path.path)?;
        if segments.len() == 1 {
            let name = segments.first()?;
            let depth = self.visible_router(name)?;
            let router = self.blocks[depth].routers.get_mut(name)?;
            router.flow.forward();
            return Some(router.summary.clone());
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
            .map(|operation| self.router_call(operation))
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
            "route_service" | "nest_service" => {
                let path = production_args(&method_call.args, &self.file.test_code).next();
                operations.push(RouterOperation::Service(ServiceCall {
                    path: path.and_then(route_path_literal),
                    is_nested: name == "nest_service",
                    span: method_span(self.file, method_call),
                }));
            }
            "nest" => self.append_nest_call(operations, method_call),
            "merge" => self.append_merge_call(operations, method_call),
            "fallback" => self.append_fallback_call(operations, method_call),
            "fallback_service" => operations.push(RouterOperation::FallbackService),
            "reset_fallback" => operations.push(RouterOperation::ResetFallback),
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
        let summary = summary.filter(RouterSummary::can_be_nested);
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

fn function_alias(local: &syn::Local, scope: &Scope) -> Option<(String, HandlerReference)> {
    let pat = match &local.pat {
        Pat::Type(typed) => typed.pat.as_ref(),
        pat => pat,
    };
    let Pat::Ident(name) = pat else {
        return None;
    };
    let init = local.init.as_ref()?;
    if name.mutability.is_some() || name.subpat.is_some() || init.diverge.is_some() {
        return None;
    }
    let target = HandlerReference::from_expr(&init.expr, scope)?;
    Some((name.ident.to_string(), target))
}

pub(super) fn ok_argument<'a>(expr: &'a Expr, file: &'a SourceFile) -> Option<&'a Expr> {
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
