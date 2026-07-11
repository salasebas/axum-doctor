use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{
    base, handler_body_diagnostics, handler_body_rule, hardcoded_secret_assignments,
    source_file_scan_rule, RuleSpec,
};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        handler_body_rule(
            RuleSpec {
                id: "AXD7002",
                title: "Environment variable read inside handler",
                category: Category::Config,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["config"],
                explanation: "Reports environment variable reads inside route handlers.",
                remediation: "Read environment configuration at startup and pass typed config into handlers.",
            },
            check_env_inside_handler,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD7003",
                title: "Hardcoded secret-like value",
                category: Category::Config,
                severity: Severity::Error,
                confidence: Confidence::Medium,
                tags: &["config", "security", "secrets"],
                explanation: "Reports hardcoded secret-like assignments without exposing literal secret values.",
                remediation: "Move secrets to environment, a secret manager, or local-only ignored configuration files.",
            },
            check_hardcoded_secret,
        ),
    ]
}

pub(super) fn check_env_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        &["std::env::var", "env::var("],
        "An environment variable is read inside an Axum handler.",
        "Load configuration at startup and store typed config in AppState.",
        "AXD7002",
        "env-var-in-handler",
    )
}

pub(super) fn check_hardcoded_secret(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for file in &context.project.source_index.files {
        for assignment in hardcoded_secret_assignments(file) {
            let line = assignment.line;
            diagnostics.push(
                base(metadata)
                    .package(file.package.clone())
                    .span(file.span_at(line, 1))
                    .message("A hardcoded secret-like value was detected.")
                    .evidence(
                        "rule",
                        format!("{} hardcoded secret-like value", metadata.id),
                    )
                    .evidence("identifier", assignment.identifier)
                    .evidence("value_class", "credential-shaped string")
                    .help(
                        "Move secrets to environment/configuration and avoid committing secret values.",
                    )
                    .fingerprint(format!(
                        "AXD7003:{}:{}:{line}",
                        file.package, file.relative_path
                    ))
                    .build(),
            );
        }
    }
    diagnostics
}
