mod config;
mod dependencies;
mod deployment;
mod handlers;
mod helpers;
mod middleware;
mod observability;
mod project;
mod registry;
mod routing;
mod runtime;

pub use registry::{built_in_rules, dev_rule_overrides};

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use crate::rule::RuleExecutionMode;

    use super::built_in_rules;

    #[test]
    fn built_in_rule_metadata_is_complete() {
        let registry = built_in_rules();
        let mut ids = BTreeSet::new();

        for rule in registry.rules() {
            let metadata = &rule.metadata;
            assert!(ids.insert(metadata.id), "duplicate rule id {}", metadata.id);
            assert!(metadata.id.starts_with("AXD"), "invalid id {}", metadata.id);
            assert!(
                !metadata.title.trim().is_empty(),
                "{} missing title",
                metadata.id
            );
            assert!(
                !metadata.explanation.trim().is_empty(),
                "{} missing explanation",
                metadata.id
            );
            assert!(
                !metadata.remediation.trim().is_empty(),
                "{} missing remediation",
                metadata.id
            );
            assert!(
                !metadata.execution_mode.as_str().is_empty(),
                "{} missing execution mode",
                metadata.id
            );
            assert!(!metadata.tags.is_empty(), "{} missing tags", metadata.id);

            if let Some(path) = metadata.required_docs_path() {
                assert!(
                    std::path::Path::new(&path).exists(),
                    "{} docs path `{}` does not exist",
                    metadata.id,
                    path
                );
                let docs_url = metadata.docs_url().unwrap_or_default();
                assert!(!docs_url.is_empty(), "{} missing docs URL", metadata.id);
                assert!(
                    docs_url.starts_with("https://github.com/salasebas/axum-doctor/blob/main/"),
                    "{} docs URL is not repository-local: {}",
                    metadata.id,
                    docs_url
                );
                assert!(
                    docs_url.ends_with(&path),
                    "{} docs URL `{}` does not point at `{}`",
                    metadata.id,
                    docs_url,
                    path
                );
            } else {
                assert!(
                    metadata.docs_url().is_some() || metadata.docs_missing_reason().is_some(),
                    "{} must have docs or an explicit missing-docs reason",
                    metadata.id
                );
            }
        }
    }

    #[test]
    fn built_in_rule_modes_match_expected_ids() {
        let expected_modes = BTreeMap::from([
            ("AXD0001", RuleExecutionMode::Workspace),
            ("AXD0002", RuleExecutionMode::Workspace),
            ("AXD0003", RuleExecutionMode::Workspace),
            ("AXD0005", RuleExecutionMode::Workspace),
            ("AXD0006", RuleExecutionMode::Workspace),
            ("AXD0007", RuleExecutionMode::Workspace),
            ("AXD1001", RuleExecutionMode::SourceFileScan),
            ("AXD1003", RuleExecutionMode::SourceFileScan),
            ("AXD1004", RuleExecutionMode::SourceFileScan),
            ("AXD2001", RuleExecutionMode::RouteIndex),
            ("AXD2003", RuleExecutionMode::RouteIndex),
            ("AXD2006", RuleExecutionMode::RouteIndex),
            ("AXD2007", RuleExecutionMode::RouteIndex),
            ("AXD2009", RuleExecutionMode::RouteIndex),
            ("AXD2010", RuleExecutionMode::RouteTree),
            ("AXD2011", RuleExecutionMode::RouteTree),
            ("AXD3001", RuleExecutionMode::SourceFileScan),
            ("AXD3002", RuleExecutionMode::SourceFileScan),
            ("AXD3003", RuleExecutionMode::SourceFileScan),
            ("AXD3004", RuleExecutionMode::SourceFileScan),
            ("AXD3005", RuleExecutionMode::SourceFileScan),
            ("AXD3006", RuleExecutionMode::SourceFileScan),
            ("AXD4001", RuleExecutionMode::SourceFileScan),
            ("AXD4003", RuleExecutionMode::SourceFileScan),
            ("AXD5002", RuleExecutionMode::HandlerBody),
            ("AXD6001", RuleExecutionMode::HandlerBody),
            ("AXD6002", RuleExecutionMode::SourceFileScan),
            ("AXD7002", RuleExecutionMode::HandlerBody),
            ("AXD7003", RuleExecutionMode::SourceFileScan),
            ("AXD8002", RuleExecutionMode::HandlerBody),
            ("AXD8003", RuleExecutionMode::HandlerBody),
            ("AXD8004", RuleExecutionMode::HandlerBody),
            ("AXD9001", RuleExecutionMode::HandlerBody),
            ("AXD11002", RuleExecutionMode::WorkspaceFileScan),
            ("AXD11003", RuleExecutionMode::WorkspaceFileScan),
            ("AXD12001", RuleExecutionMode::DependencyGraph),
        ]);
        let registry = built_in_rules();

        assert_eq!(
            registry.rules().len(),
            expected_modes.len(),
            "mode expectations must cover every built-in rule"
        );
        for rule in registry.rules() {
            assert_eq!(
                expected_modes.get(rule.metadata.id),
                Some(&rule.metadata.execution_mode),
                "{} must declare its expected execution mode",
                rule.metadata.id
            );
        }
    }

    #[test]
    fn source_scanning_rules_declare_source_modes() {
        let raw_source_rule_ids = BTreeSet::from([
            "AXD1001", "AXD1003", "AXD1004", "AXD3001", "AXD3002", "AXD3003", "AXD3004", "AXD3005",
            "AXD3006", "AXD4001", "AXD4003", "AXD5002", "AXD6001", "AXD6002", "AXD7002", "AXD7003",
            "AXD8002", "AXD8003", "AXD8004", "AXD9001",
        ]);

        for rule in built_in_rules().rules() {
            if raw_source_rule_ids.contains(rule.metadata.id) {
                assert!(
                    rule.metadata.execution_mode.permits_raw_source_scan(),
                    "{} scans source text but declares {}",
                    rule.metadata.id,
                    rule.metadata.execution_mode.as_str()
                );
            }
        }
    }
}
