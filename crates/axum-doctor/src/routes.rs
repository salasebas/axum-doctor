use serde::{Deserialize, Serialize};
use web_doctor_core::{Confidence, SourceSpan};
use web_doctor_engine::model::HttpMethod;

/// Discovered Axum routes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteIndex {
    pub routes: Vec<RouteInfo>,
    pub routers: Vec<RouterTopology>,
    pub unresolved_references: Vec<UnresolvedRouteReference>,
    #[serde(skip)]
    pub(crate) registrations: Vec<Vec<PathRegistration>>,
    #[serde(skip)]
    pub(crate) build_panics: Vec<BuildPanic>,
}

/// A path that a root router registers on every build, in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathRegistration {
    pub(crate) package: String,
    pub(crate) path: String,
    pub(crate) target: RegistrationTarget,
    pub(crate) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RegistrationTarget {
    Methods(Vec<HttpMethod>),
    Service,
    NestedService { at_root: bool },
}

/// A router call that panics in at least one Axum version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildPanic {
    pub(crate) package: String,
    pub(crate) cause: BuildPanicCause,
    pub(crate) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BuildPanicCause {
    NestAtRoot {
        prefix: String,
    },
    NestWithoutSlash {
        prefix: String,
        registers_routes: bool,
    },
    RouteWithoutSlash {
        path: String,
    },
    MergedFallbacks,
}

impl RouteIndex {
    #[cfg(feature = "unstable-api")]
    pub fn package_routes<'a>(&'a self, package: &'a str) -> impl Iterator<Item = &'a RouteInfo> {
        self.routes
            .iter()
            .filter(move |route| route.package == package)
    }

    #[cfg(feature = "unstable-api")]
    #[must_use]
    pub fn has_path(&self, paths: &[String]) -> bool {
        self.routes.iter().any(|route| paths.contains(&route.path))
    }

    pub(crate) fn package_has_unresolved_routes(&self, package: &str) -> bool {
        self.unresolved_references
            .iter()
            .any(|reference| reference.package == package)
    }

    pub fn package_route_layers<'a>(
        &'a self,
        package: &'a str,
    ) -> impl Iterator<Item = &'a RouteLayer> {
        self.routers
            .iter()
            .flat_map(|router| router.route_layers.iter())
            .filter(move |layer| layer.package == package)
    }
}

/// Route information extracted from source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteInfo {
    pub package: String,
    pub method: HttpMethod,
    pub router_id: String,
    pub declared_path: String,
    pub path: String,
    pub canonical_path: String,
    pub handler_name: Option<String>,
    pub handler_qualified_path: Option<String>,
    pub span: SourceSpan,
    pub layers: Vec<String>,
    pub route_layers: Vec<String>,
    pub router_layers: Vec<String>,
    pub state: Vec<String>,
    pub auth_markers: Vec<String>,
    pub confidence: Confidence,
}

/// Statically inferred Axum router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterTopology {
    pub id: String,
    pub package: String,
    pub label: Option<String>,
    pub span: SourceSpan,
    pub routes: Vec<RouteNode>,
    pub nested: Vec<NestedRouterEdge>,
    pub merges: Vec<MergeEdge>,
    pub fallbacks: Vec<FallbackInfo>,
    pub route_layers: Vec<RouteLayer>,
    pub router_layers: Vec<RouterLayer>,
    pub state: Vec<StateAttachment>,
    pub unresolved_references: Vec<UnresolvedRouteReference>,
    pub confidence: Confidence,
}

/// Route node within a router topology.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteNode {
    pub id: String,
    pub router_id: String,
    pub route: RouteInfo,
}

/// Nested router edge from one router expression to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedRouterEdge {
    pub parent_router_id: String,
    pub child_router_id: Option<String>,
    pub prefix: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
    pub unresolved_reference: Option<String>,
}

/// Merged router edge from one router expression to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeEdge {
    pub parent_router_id: String,
    pub child_router_id: Option<String>,
    pub span: SourceSpan,
    pub confidence: Confidence,
    pub unresolved_reference: Option<String>,
}

/// Fallback handler attached to a router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackInfo {
    pub router_id: String,
    pub handler: Option<String>,
    pub handler_qualified_path: Option<String>,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Route-layer middleware attached to routes that already exist at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteLayer {
    pub router_id: String,
    /// Package that contains the call.
    pub package: String,
    pub layer: String,
    pub span: SourceSpan,
    pub routes_before: usize,
    pub confidence: Confidence,
}

/// Router-layer middleware attached to routes that already exist at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterLayer {
    pub router_id: String,
    /// Package that contains the call.
    pub package: String,
    pub layer: String,
    pub span: SourceSpan,
    pub routes_before: usize,
    pub confidence: Confidence,
}

/// State value attached to a router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateAttachment {
    pub router_id: String,
    pub state: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Topology reference that static extraction could not resolve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedRouteReference {
    pub package: String,
    pub router_id: String,
    pub kind: UnresolvedRouteReferenceKind,
    pub reference: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Kind of unresolved route topology reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnresolvedRouteReferenceKind {
    Nest,
    Merge,
    Router,
    Route,
    Routes,
}
