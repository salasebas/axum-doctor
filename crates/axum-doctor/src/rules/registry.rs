use std::sync::LazyLock;

use crate::diagnostic_pipeline::pipeline_diagnostic_metadata;
use crate::rule::RuleRegistry;

use super::{
    body_limits, config, deployment, handlers, middleware, observability, ordering, outbound,
    project, routing, runtime,
};

/// All built-in rules and pipeline diagnostics.
#[must_use]
pub fn built_in_rules() -> &'static RuleRegistry<'static> {
    static RULES: LazyLock<RuleRegistry<'static>> = LazyLock::new(build_registry);
    &RULES
}

pub(crate) fn build_registry<'p>() -> RuleRegistry<'p> {
    let mut registry = RuleRegistry::new();
    registry.extend(project::rules());
    registry.extend_catalog_only(pipeline_diagnostic_metadata());
    registry.extend(runtime::rules());
    registry.extend(routing::rules());
    registry.extend(middleware::rules());
    registry.extend(body_limits::rules());
    registry.extend(ordering::rules());
    registry.extend(observability::rules());
    registry.extend(handlers::database_rules());
    registry.extend(handlers::http_client_rules());
    registry.extend(outbound::response_rules());
    registry.extend(handlers::errors_rules());
    registry.extend(routing::security_rules());
    registry.extend(config::security_rules());
    registry.extend(deployment::rules());

    registry
}
