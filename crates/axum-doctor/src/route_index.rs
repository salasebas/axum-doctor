mod extract;
mod materialize;
mod model;
mod names;
mod paths;
mod symbols;

use std::collections::BTreeSet;

use crate::config::DoctorConfig;
use crate::model::{RouteIndex, SourceIndex, WorkspaceInfo};

use self::extract::extract_topology;
use self::model::ExtractedTopology;
pub(crate) use self::model::FunctionSymbolKey;
#[cfg(feature = "unstable-api")]
pub use self::paths::canonicalize_route;
pub(crate) use self::paths::{
    candidate_paths, path_segments, rooted_segments, rooted_target, route_path_literal, ABSOLUTE,
};
pub(crate) use self::symbols::{Caller, FunctionSymbolIndex};

/// Build an Axum route topology index from Rust syntax.
#[must_use]
pub fn build_route_index(
    source_index: &mut SourceIndex,
    workspace: &WorkspaceInfo,
    config: &DoctorConfig,
) -> RouteIndex {
    let symbols = FunctionSymbolIndex::new(source_index, workspace, &config.detect.auth_extractors);
    let mut topology = ExtractedTopology::default();
    let mut first_route = 0;
    for file in source_index.production_files() {
        let mut extracted = extract_topology(file, config, &symbols);
        if file.view == 0 {
            first_route = topology.routes.len();
        } else {
            let previous = &topology.routes[first_route..];
            extracted.routes.retain(|route| {
                !previous.iter().any(|other| {
                    route.span == other.span
                        && route.method == other.method
                        && route.path == other.path
                        && route.handler_qualified_path == other.handler_qualified_path
                        && route.auth_markers == other.auth_markers
                        && route.confidence == other.confidence
                        && route.layers == other.layers
                        && route.state == other.state
                })
            });
        }
        topology.extend(extracted);
    }

    let handlers = topology
        .handler_keys
        .iter()
        .map(|key| (&key.package, &key.file, key.view, key.start))
        .collect::<BTreeSet<_>>();
    for file in &mut source_index.files {
        for function in &mut file.functions {
            function.is_handler = handlers.contains(&(
                &file.package,
                &file.scanned_path,
                file.view,
                function.range.start,
            ));
        }
    }

    RouteIndex {
        routes: topology.routes,
        routers: topology.routers,
        unresolved_references: topology.unresolved_references,
    }
}
