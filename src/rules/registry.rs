use std::collections::BTreeMap;

use crate::config::{RuleConfig, RuleSeverity};
use crate::diagnostic_pipeline::pipeline_diagnostic_metadata;
use crate::rule::{RuleDefinition, RuleMetadata, RuleRegistry};

use super::{
    config, dependencies, deployment, handlers, middleware, observability, project, routing,
    runtime,
};

/// All built-in rules and pipeline diagnostics.
#[must_use]
pub fn built_in_rules() -> RuleRegistry {
    let mut rules = Vec::new();
    let mut catalog = Vec::new();

    append_rules(&mut rules, &mut catalog, project::rules());
    catalog.extend(pipeline_diagnostic_metadata());
    append_rules(&mut rules, &mut catalog, runtime::rules());
    append_rules(&mut rules, &mut catalog, routing::rules());
    append_rules(&mut rules, &mut catalog, middleware::rules());
    append_rules(&mut rules, &mut catalog, observability::rules());
    append_rules(&mut rules, &mut catalog, handlers::database_rules());
    append_rules(&mut rules, &mut catalog, handlers::http_client_rules());
    append_rules(&mut rules, &mut catalog, config::rules());
    append_rules(&mut rules, &mut catalog, handlers::errors_rules());
    append_rules(&mut rules, &mut catalog, routing::security_rules());
    append_rules(&mut rules, &mut catalog, deployment::rules());
    append_rules(&mut rules, &mut catalog, dependencies::rules());

    RuleRegistry::new(rules, catalog)
}

fn append_rules(
    rules: &mut Vec<RuleDefinition>,
    catalog: &mut Vec<RuleMetadata>,
    mut section: Vec<RuleDefinition>,
) {
    catalog.extend(section.iter().map(|rule| rule.metadata.clone()));
    rules.append(&mut section);
}

/// Default config overrides for development.
#[must_use]
#[allow(dead_code)]
pub fn dev_rule_overrides() -> BTreeMap<String, RuleConfig> {
    let mut rules = BTreeMap::new();
    rules.insert(
        "AXD3005".to_string(),
        RuleConfig {
            enabled: Some(true),
            severity: Some(RuleSeverity::Warn),
            confidence: None,
        },
    );
    rules
}
