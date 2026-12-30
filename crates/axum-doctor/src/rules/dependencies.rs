use web_doctor_core::rust_rules::duplicate_runtime_crates;

use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::dependency_graph_rule;

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![dependency_graph_rule(
        duplicate_runtime_crates::spec("AXD12001"),
        check_duplicate_runtime_crates,
    )
    .opt_in()]
}

pub(super) fn check_duplicate_runtime_crates(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let core_crates = [
        "axum",
        "tower",
        "tower-http",
        "tokio",
        "hyper",
        "http",
        "http-body",
        "bytes",
        "tracing",
        "serde",
        "sqlx",
        "reqwest",
    ];
    duplicate_runtime_crates::check(
        metadata,
        core_crates.into_iter().filter_map(|name| {
            context
                .project
                .dependencies
                .versions_for(name)
                .map(|versions| (name, versions))
        }),
    )
}
