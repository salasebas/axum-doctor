use std::collections::BTreeSet;

use crate::model::{
    Confidence, FallbackInfo, MergeEdge, NestedRouterEdge, RouteInfo, RouteLayer, RouteNode,
    RouterLayer, RouterTopology, SourceSpan, StateAttachment, UnresolvedRouteReference,
    UnresolvedRouteReferenceKind,
};

use super::model::{
    FunctionSymbolKey, HandlerReference, MaterializedRoute, RouteCall, RouterOperation,
    RouterSummary,
};
use super::paths::{
    canonicalize_route, join_paths, min_confidence, push_unique_string, push_unique_strings,
};
use super::symbols::FunctionSymbolIndex;

pub(super) struct TopologyMaterializer<'a> {
    pub(super) symbols: &'a FunctionSymbolIndex,
    pub(super) routes: Vec<RouteInfo>,
    pub(super) routers: Vec<RouterTopology>,
    pub(super) unresolved_references: Vec<UnresolvedRouteReference>,
    pub(super) handler_keys: Vec<FunctionSymbolKey>,
    pub(super) materialized_roots: BTreeSet<String>,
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
        self.routes
            .extend(routes.methods.into_iter().map(|route| route.info));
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

        for operation in &summary.operations {
            match operation {
                RouterOperation::Route(route) => {
                    self.materialize_route_call(
                        summary,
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
                    for route in &mut routes.methods {
                        route.info.route_layers.push(layer.layer.clone());
                        route.info.layers.push(layer.layer.clone());
                        push_unique_strings(&mut route.info.auth_markers, &layer.auth_markers);
                    }
                    route_layers.push(RouteLayer {
                        router_id: summary.id.clone(),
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
                    auth_markers: method_call.auth_markers.clone(),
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
            let resolution = self.symbols.resolve(
                handler.scope.caller(&summary.package, &handler.segments),
                handler,
            );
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
