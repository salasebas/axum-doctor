use std::sync::LazyLock;

use crate::diagnostic_pipeline::pipeline_diagnostic_metadata;
use crate::rule::RuleRegistry;

use super::{
    config, dependencies, deployment, handlers, middleware, observability, project, routing,
    runtime,
};

/// All built-in rules and pipeline diagnostics.
#[must_use]
pub fn built_in_rules() -> &'static RuleRegistry {
    static RULES: LazyLock<RuleRegistry> = LazyLock::new(build_registry);
    &RULES
}

fn build_registry() -> RuleRegistry {
    let mut registry = RuleRegistry::new();
    registry.extend(project::rules());
    registry.extend_catalog_only(pipeline_diagnostic_metadata());
    registry.extend(runtime::rules());
    registry.extend(routing::rules());
    registry.extend(middleware::rules());
    registry.extend(observability::rules());
    registry.extend(handlers::database_rules());
    registry.extend(handlers::http_client_rules());
    registry.extend(config::rules());
    registry.extend(handlers::errors_rules());
    registry.extend(routing::security_rules());
    registry.extend(deployment::rules());
    registry.extend(dependencies::rules());

    registry
}
