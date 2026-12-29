mod extract;
mod materialize;
mod model;
mod names;
mod paths;
mod symbols;

use crate::config::DoctorConfig;
use crate::model::{RouteIndex, SourceIndex};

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
pub fn build_route_index(source_index: &mut SourceIndex, config: &DoctorConfig) -> RouteIndex {
    let symbols = FunctionSymbolIndex::new(source_index);
    let mut topology = ExtractedTopology::default();
    for file in &source_index.files {
        topology.extend(extract_topology(file, config, &symbols));
    }

    for handler_key in &topology.handler_keys {
        for file in source_index.files.iter_mut().filter(|file| {
            file.package == handler_key.package && file.relative_path == handler_key.file
        }) {
            for function in &mut file.functions {
                if function.range.start.line == handler_key.start_line
                    && function.name == handler_key.name
                {
                    function.is_handler = true;
                }
            }
        }
    }

    RouteIndex {
        routes: topology.routes,
        routers: topology.routers,
        unresolved_references: topology.unresolved_references,
    }
}
