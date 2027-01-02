//! Unstable implementation details exposed for temporary tooling and tests.
//!
//! These symbols are not part of the stable facade and may change before
//! `0.1.0` without a compatibility guarantee. They are available only when the
//! non-default `unstable-api` feature is enabled.

use web_doctor_engine::model::{DependencyIndex, SourceIndex, WorkspaceInfo};
use web_doctor_engine::resolution::{FunctionSymbolIndex, Handlers};

use crate::api::analyzer;
use crate::route_index::build_route_index;
use crate::{DoctorConfig, DoctorResult, ScanCacheKey, ScanOptions};

pub use crate::route_index::canonicalize_route;
pub use crate::routes::{RouteIndex, RouteInfo, UnresolvedRouteReferenceKind};
pub use web_doctor_engine::model::{HttpMethod, ModuleKind};

/// A scanned project with its full dependency graph and Axum routes.
pub struct ProjectSnapshot {
    pub workspace: WorkspaceInfo,
    /// Every package in Cargo's resolved graph.
    pub dependencies: DependencyIndex,
    pub source_index: SourceIndex,
    pub route_index: RouteIndex,
    pub handlers: Handlers,
    pub cache_key: ScanCacheKey,
}

pub fn build_project_snapshot(
    options: &ScanOptions,
) -> DoctorResult<(ProjectSnapshot, DoctorConfig)> {
    let (project, dependencies, config) = analyzer().load_project_with_dependencies(options)?;
    let symbols = FunctionSymbolIndex::new(&project.source_index, &project.workspace);
    let (route_index, handlers) = build_route_index(
        &project,
        &symbols,
        &config.detect,
        &config.detect.auth_extractors,
    );
    let snapshot = ProjectSnapshot {
        workspace: project.workspace,
        dependencies,
        source_index: project.source_index,
        route_index,
        handlers,
        cache_key: project.cache_key,
    };
    Ok((snapshot, config.into()))
}
