use std::collections::BTreeSet;

use crate::model::{
    Confidence, FallbackInfo, MergeEdge, NestedRouterEdge, RouteInfo, RouteLayer, RouteNode,
    RouterLayer, RouterTopology, SourceFile, SourceSpan, StateAttachment, UnresolvedRouteReference,
    UnresolvedRouteReferenceKind,
};

use super::model::{
    FileId, FunctionSymbolKey, HandlerReference, MaterializedRoute, RouteCall, RouterCall,
    RouterOperation, RouterSummary,
};
use super::paths::{
    canonicalize_route, join_paths, min_confidence, push_unique_string, push_unique_strings,
};
use super::symbols::{FunctionSymbolIndex, HandlerResolution};

pub(super) struct TopologyMaterializer<'a> {
    pub(super) symbols: &'a FunctionSymbolIndex,
    pub(super) files: &'a [&'a SourceFile],
    pub(super) routes: Vec<(FileId, RouteInfo)>,
    pub(super) routers: Vec<RouterTopology>,
    pub(super) unresolved_references: Vec<UnresolvedRouteReference>,
    pub(super) handler_keys: BTreeSet<FunctionSymbolKey>,
}

#[derive(Default)]
struct MaterializedRoutes {
    methods: Vec<MaterializedRoute>,
    unindexed_count: usize,
}

impl MaterializedRoutes {
    fn len(&self) -> usize {
        self.methods.len() + self.unindexed_count
    }

    fn extend(&mut self, child: Self) {
        self.methods.extend(child.methods);
        self.unindexed_count += child.unindexed_count;
    }
}

impl TopologyMaterializer<'_> {
    pub(super) fn materialize_root(&mut self, root: &RouterSummary) {
        let routes = self.materialize_summary(root, "", &[]);
        self.routes.extend(
            routes
                .methods
                .into_iter()
                .map(|route| (route.file, route.info)),
        );
    }

    fn package(&self, file: FileId) -> String {
        self.files[file.0].package.clone()
    }

    fn materialize_summary(
        &mut self,
        summary: &RouterSummary,
        prefix: &str,
        inherited_state: &[String],
    ) -> MaterializedRoutes {
        let mut routes = MaterializedRoutes::default();
        let mut nested = Vec::new();
        let mut merges = Vec::new();
        let mut fallbacks = Vec::new();
        let mut route_layers = Vec::new();
        let mut router_layers = Vec::new();
        let mut state = Vec::new();
        let mut unresolved_references = Vec::new();
        let unresolved_at_entry = self.unresolved_references.len();
        let mut active_state = inherited_state.to_vec();
        let mut confidence = summary.initial_confidence;

        for RouterCall { file, operation } in &summary.operations {
            let file = *file;
            match operation {
                RouterOperation::Route(route) => {
                    self.materialize_route_call(
                        summary,
                        file,
                        prefix,
                        route,
                        &active_state,
                        &mut routes.methods,
                    );
                }
                RouterOperation::Service => routes.unindexed_count += 1,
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
                            file,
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
                            file,
                            UnresolvedRouteReferenceKind::Merge,
                            &merge.router.reference,
                            &merge.router.span,
                        ));
                    }
                }
                RouterOperation::Fallback(fallback) => {
                    let resolution = self.resolve_handler(fallback.handler.as_ref());
                    fallbacks.push(FallbackInfo {
                        router_id: summary.id.clone(),
                        handler: resolution.name,
                        handler_qualified_path: resolution.qualified_path,
                        span: fallback.span.clone(),
                        confidence: resolution.confidence,
                    });
                    confidence = min_confidence(confidence, resolution.confidence);
                }
                RouterOperation::RouteLayer(layer) => {
                    let before = routes.len();
                    for route in &mut routes.methods {
                        route.info.route_layers.push(layer.layer.clone());
                        route.info.layers.push(layer.layer.clone());
                        push_unique_strings(&mut route.info.auth_markers, &layer.auth_markers);
                    }
                    route_layers.push(RouteLayer {
                        router_id: summary.id.clone(),
                        package: self.package(file),
                        layer: layer.layer.clone(),
                        span: layer.span.clone(),
                        routes_before: before,
                        routes_after: 0,
                        confidence: if unresolved_references.is_empty()
                            && self.unresolved_references.len() == unresolved_at_entry
                        {
                            summary.initial_confidence
                        } else {
                            Confidence::Low
                        },
                    });
                }
                RouterOperation::RouterLayer(layer) => {
                    let before = routes.len();
                    for route in &mut routes.methods {
                        route.info.router_layers.push(layer.layer.clone());
                        route.info.layers.push(layer.layer.clone());
                        push_unique_strings(&mut route.info.auth_markers, &layer.auth_markers);
                    }
                    router_layers.push(RouterLayer {
                        router_id: summary.id.clone(),
                        package: self.package(file),
                        layer: layer.layer.clone(),
                        span: layer.span.clone(),
                        routes_before: before,
                        routes_after: 0,
                        confidence: Confidence::High,
                    });
                }
                RouterOperation::State(state_call) => {
                    let state_value = state_call.state.clone();
                    for route in &mut routes.methods {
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
                    routes.unindexed_count += unresolved.known_registrations;
                    confidence = Confidence::Low;
                    unresolved_references.push(self.unresolved_reference(
                        summary,
                        file,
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
            .methods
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
            package: self.package(summary.file),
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
        file: FileId,
        prefix: &str,
        route: &RouteCall,
        active_state: &[String],
        routes: &mut Vec<MaterializedRoute>,
    ) {
        let effective_path = join_paths(prefix, &route.path);
        let canonical_path = canonicalize_route(&effective_path);
        for method_call in &route.methods {
            let resolution = self.resolve_handler(method_call.handler.as_ref());
            let mut auth_markers = method_call.auth_markers.clone();
            push_unique_strings(&mut auth_markers, &resolution.auth_markers);

            let route_id = format!(
                "{}:{}:{}:{}",
                summary.id,
                method_call.method.as_str(),
                effective_path,
                route.span.line
            );
            routes.push(MaterializedRoute {
                id: route_id,
                file,
                info: RouteInfo {
                    package: self.package(file),
                    method: method_call.method,
                    router_id: summary.id.clone(),
                    declared_path: route.path.clone(),
                    path: effective_path.clone(),
                    canonical_path: canonical_path.clone(),
                    handler_name: resolution.name,
                    handler_qualified_path: resolution.qualified_path,
                    span: route.span.clone(),
                    layers: Vec::new(),
                    route_layers: Vec::new(),
                    router_layers: Vec::new(),
                    state: active_state.to_vec(),
                    auth_markers,
                    confidence: resolution.confidence,
                },
            });
        }
    }

    fn resolve_handler(&mut self, handler: Option<&HandlerReference>) -> HandlerResolution {
        let mut resolution = self.symbols.resolve(handler);
        if let Some(key) = resolution.key.take() {
            self.handler_keys.insert(key);
        }
        resolution
    }

    fn unresolved_reference(
        &self,
        summary: &RouterSummary,
        file: FileId,
        kind: UnresolvedRouteReferenceKind,
        reference: &str,
        span: &SourceSpan,
    ) -> UnresolvedRouteReference {
        UnresolvedRouteReference {
            package: self.package(file),
            router_id: summary.id.clone(),
            kind,
            reference: reference.to_string(),
            span: span.clone(),
            confidence: Confidence::Low,
        }
    }
}
