mod bindings;
mod blocks;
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
pub(crate) use self::model::FunctionSymbolKey;
#[cfg(feature = "unstable-api")]
pub use self::paths::canonicalize_route;
#[cfg(not(feature = "unstable-api"))]
pub(crate) use self::paths::canonicalize_route;
pub(crate) use self::paths::{
    candidate_paths, join_paths, method_span, path_segments, rooted_segments, rooted_target,
    route_path_literal, ABSOLUTE,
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
    let files = source_index.production_files().collect::<Vec<_>>();
    let topology = extract_topology(&files, config, &symbols);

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
        registrations: topology.registrations,
        build_panics: topology.build_panics,
    }
}
