use std::sync::LazyLock;

use crate::rule::RuleRegistry;

use super::{body_limits, handlers, middleware, ordering, routing, server};

/// The rules that only apply to Axum.
#[must_use]
pub(crate) fn built_in_rules() -> &'static RuleRegistry<'static> {
    static RULES: LazyLock<RuleRegistry<'static>> = LazyLock::new(build_registry);
    &RULES
}

pub(crate) fn build_registry<'p>() -> RuleRegistry<'p> {
    let mut registry = RuleRegistry::new();
    registry.extend(routing::rules());
    registry.extend(middleware::rules());
    registry.extend(body_limits::rules());
    registry.extend(ordering::rules());
    registry.extend(handlers::rules());
    registry.extend(routing::security_rules());
    registry.extend(server::rules());

    registry
}
