use std::collections::{BTreeMap, BTreeSet};

use web_doctor_core::{Confidence, SourceSpan};
use web_doctor_engine::model::SourceFile;
use web_doctor_engine::resolution::{
    FunctionReference, FunctionResolution, FunctionSymbolIndex, FunctionSymbolKey,
};

use crate::routes::{
    BuildPanic, BuildPanicCause, FallbackInfo, MergeEdge, NestedRouterEdge, PathRegistration,
    RegistrationTarget, RouteInfo, RouteLayer, RouteNode, RouterLayer, RouterTopology,
    StateAttachment, UnresolvedRouteReference, UnresolvedRouteReferenceKind,
};

use super::auth_extractors::AuthExtractors;
use super::model::{
    FileId, MaterializedRoute, RouteCall, RouterCall, RouterOperation, RouterSummary, ServiceCall,
};
use super::paths::{
    canonicalize_route, join_paths, min_confidence, push_unique_string, push_unique_strings,
};

pub(super) struct TopologyMaterializer<'a> {
    pub(super) symbols: &'a FunctionSymbolIndex,
    pub(super) auth_extractors: &'a AuthExtractors,
    pub(super) files: &'a [&'a SourceFile],
    pub(super) routes: Vec<(FileId, RouteInfo)>,
    pub(super) routers: Vec<RouterTopology>,
    pub(super) unresolved_references: Vec<UnresolvedRouteReference>,
    pub(super) handler_keys: BTreeSet<FunctionSymbolKey>,
    pub(super) registrations: Vec<Vec<PathRegistration>>,
    pub(super) build_panics: Vec<BuildPanic>,
}

#[derive(Default)]
struct MaterializedRoutes {
    methods: Vec<MaterializedRoute>,
    unindexed_count: usize,
    registrations: Vec<PathRegistration>,
    has_fallback: bool,
    has_other_returns: bool,
}

impl MaterializedRoutes {
    fn len(&self) -> usize {
        self.methods.len() + self.unindexed_count
    }

    fn extend(&mut self, child: Self, conditional: bool) {
        if !conditional && !child.has_other_returns {
            self.registrations.extend(child.registrations);
        }
        self.methods.extend(child.methods);
        self.unindexed_count += child.unindexed_count;
    }
}

impl TopologyMaterializer<'_> {
    pub(super) fn materialize_root(&mut self, root: &RouterSummary) {
        let routes = self.materialize_summary(root, "", &[]);
        self.registrations.push(routes.registrations);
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

        for RouterCall {
            file,
            conditional,
            operation,
        } in &summary.operations
        {
            let (file, conditional) = (*file, *conditional);
            match operation {
                RouterOperation::Route(route) => {
                    self.check_route_path(file, &route.path, &route.span);
                    if !conditional {
                        routes.registrations.push(PathRegistration {
                            package: self.package(file),
                            path: join_paths(prefix, &route.path),
                            target: RegistrationTarget::Methods(
                                route.methods.iter().map(|call| call.method).collect(),
                            ),
                            span: route.span.clone(),
                        });
                    }
                    self.materialize_route_call(
                        summary,
                        file,
                        prefix,
                        route,
                        &active_state,
                        &mut routes.methods,
                    );
                }
                RouterOperation::Service(service) => {
                    routes.unindexed_count += 1;
                    let registration = self.service_registration(file, prefix, service);
                    if !conditional {
                        routes.registrations.extend(registration);
                    }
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
                        let child = self.materialize_summary(child, &nested_prefix, &active_state);
                        let registers_routes =
                            !child.registrations.is_empty() && !child.has_other_returns;
                        self.check_nest_path(file, &nest.prefix, registers_routes, &nest.span);
                        routes.extend(child, conditional);
                    } else {
                        self.check_nest_path(file, &nest.prefix, false, &nest.span);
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
                        let child = self.materialize_summary(child, prefix, &active_state);
                        if routes.has_fallback && child.has_fallback {
                            self.record_panic(file, BuildPanicCause::MergedFallbacks, &merge.span);
                        }
                        routes.has_fallback |= child.has_fallback && !conditional;
                        routes.extend(child, conditional);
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
                RouterOperation::FallbackService => routes.has_fallback |= !conditional,
                RouterOperation::ResetFallback => routes.has_fallback = false,
                RouterOperation::Fallback(fallback) => {
                    routes.has_fallback |= !conditional;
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
                    if unresolved.kind == UnresolvedRouteReferenceKind::Router {
                        routes.has_fallback = false;
                        routes.has_other_returns = true;
                    }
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

    fn service_registration(
        &mut self,
        file: FileId,
        prefix: &str,
        service: &ServiceCall,
    ) -> Option<PathRegistration> {
        let path = service.path.as_deref()?;
        let target = if service.is_nested {
            self.check_nest_path(file, path, true, &service.span);
            RegistrationTarget::NestedService {
                at_root: matches!(path, "" | "/"),
            }
        } else {
            self.check_route_path(file, path, &service.span);
            RegistrationTarget::Service
        };
        Some(PathRegistration {
            package: self.package(file),
            path: join_paths(prefix, path),
            target,
            span: service.span.clone(),
        })
    }

    fn check_route_path(&mut self, file: FileId, path: &str, span: &SourceSpan) {
        if !path.starts_with('/') {
            let path = path.to_owned();
            self.record_panic(file, BuildPanicCause::RouteWithoutSlash { path }, span);
        }
    }

    fn check_nest_path(
        &mut self,
        file: FileId,
        prefix: &str,
        registers_routes: bool,
        span: &SourceSpan,
    ) {
        let cause = match prefix {
            "" | "/" => BuildPanicCause::NestAtRoot {
                prefix: prefix.to_owned(),
            },
            _ if !prefix.starts_with('/') => BuildPanicCause::NestWithoutSlash {
                prefix: prefix.to_owned(),
                registers_routes,
            },
            _ => return,
        };
        self.record_panic(file, cause, span);
    }

    fn record_panic(&mut self, file: FileId, cause: BuildPanicCause, span: &SourceSpan) {
        let panic = BuildPanic {
            package: self.package(file),
            cause,
            span: span.clone(),
        };
        if !self.build_panics.contains(&panic) {
            self.build_panics.push(panic);
        }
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
            push_unique_strings(&mut auth_markers, &self.auth_extractors.of(&resolution));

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

    fn resolve_handler(&mut self, handler: Option<&FunctionReference>) -> FunctionResolution {
        let resolution = self.symbols.resolve(handler);
        self.handler_keys.extend(resolution.key().cloned());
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

pub(super) fn merge_file_views(
    files: &[&SourceFile],
    routes: Vec<(FileId, RouteInfo)>,
) -> Vec<RouteInfo> {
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
