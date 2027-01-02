mod auth_extractors;
mod bindings;
mod blocks;
mod extract;
mod materialize;
mod model;
mod paths;
mod serve_calls;

use crate::config::DoctorConfig;
use crate::model::{RouteIndex, SourceIndex, WorkspaceInfo};
use crate::resolution::{FunctionSymbolIndex, Handlers};

use self::auth_extractors::AuthExtractors;
use self::extract::extract_topology;
#[cfg(feature = "unstable-api")]
pub use self::paths::canonicalize_route;
#[cfg(not(feature = "unstable-api"))]
pub(crate) use self::paths::canonicalize_route;
pub(crate) use self::paths::{join_paths, method_span, route_path_literal};
pub(crate) use self::serve_calls::serve_calls;

/// Build an Axum route topology index from Rust syntax.
#[must_use]
pub(crate) fn build_route_index(
    source_index: &SourceIndex,
    workspace: &WorkspaceInfo,
    config: &DoctorConfig,
) -> (RouteIndex, Handlers) {
    let symbols = FunctionSymbolIndex::new(source_index, workspace);
    let files = source_index.production_files().collect::<Vec<_>>();
    let auth_extractors = if cfg!(feature = "unstable-api") || config.rule_enabled("AXD9001") {
        AuthExtractors::find(&files, &config.detect.auth_extractors)
    } else {
        AuthExtractors::default()
    };
    let topology = extract_topology(&files, config, &symbols, &auth_extractors);
    let routes = RouteIndex {
        routes: topology.routes,
        routers: topology.routers,
        unresolved_references: topology.unresolved_references,
        registrations: topology.registrations,
        build_panics: topology.build_panics,
    };
    (routes, topology.handlers)
}
