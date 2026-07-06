use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::{
    base, find_lines, handler_body_diagnostics, looks_like_secret_line, safe_secret_identifier,
};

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
    find_lines(context, looks_like_secret_line)
        .into_iter()
        .map(|(file, line, text)| {
            let mut diagnostic = base(metadata)
                .package(file.package.clone())
                .span(file.span_at(line, 1))
                .message("A hardcoded secret-like value was detected.")
                .evidence(
                    "rule",
                    format!("{} hardcoded secret-like value", metadata.id),
                );

            if let Some(identifier) = safe_secret_identifier(text) {
                diagnostic = diagnostic.evidence("identifier", identifier);
            }

            diagnostic
                .evidence("value_class", "credential-shaped string")
                .help(
                    "Move secrets to environment/configuration and avoid committing secret values.",
                )
                .fingerprint(format!(
                    "AXD7003:{}:{}:{line}",
                    file.package, file.relative_path
                ))
                .build()
        })
        .collect()
}
