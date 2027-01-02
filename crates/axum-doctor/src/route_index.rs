mod auth_extractors;
mod bindings;
mod blocks;
mod extract;
mod materialize;
mod model;
mod paths;
mod serve_calls;

use web_doctor_engine::config::DetectConfig;
use web_doctor_engine::model::Project;
use web_doctor_engine::resolution::{FunctionSymbolIndex, Handlers};

use crate::routes::RouteIndex;

use self::auth_extractors::AuthExtractors;
use self::extract::extract_topology;

pub use self::paths::canonicalize_route;
pub(crate) use self::paths::{join_paths, method_span, route_path_literal};
pub(crate) use self::serve_calls::serve_calls;

/// Builds the Axum routes and the handlers they call.
///
/// Handlers carry the `auth_extractors` that they name.
pub(crate) fn build_route_index(
    project: &Project,
    detect: &DetectConfig,
    auth_extractors: &[String],
) -> (RouteIndex, Handlers) {
    let symbols = FunctionSymbolIndex::new(&project.source_index, &project.workspace);
    let files = project.source_index.production_files().collect::<Vec<_>>();
    let auth_extractors = AuthExtractors::find(&files, auth_extractors);
    let topology = extract_topology(&files, detect, &symbols, &auth_extractors);
    let routes = RouteIndex {
        routes: topology.routes,
        routers: topology.routers,
        unresolved_references: topology.unresolved_references,
        registrations: topology.registrations,
        build_panics: topology.build_panics,
    };
    (routes, topology.handlers)
}
