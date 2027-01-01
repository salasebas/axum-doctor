use crate::model::{Diagnostic, SourceFile};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::{reqwest_client_without_timeout, HandlerRule};

use super::helpers::{handler_body_diagnostics, handler_body_rule, source_file_scan_rule};
use super::inbound::classify_clients;

pub(crate) const PANIC_IN_HANDLER: &str = "AXD8004";

pub(super) fn database_rules() -> Vec<RuleDefinition> {
    vec![handler_body_rule(
        HandlerRule::DatabasePool.spec("AXD5002"),
        check_pool_inside_handler,
    )]
}

pub(super) fn http_client_rules() -> Vec<RuleDefinition> {
    vec![
        handler_body_rule(
            HandlerRule::HttpClient.spec("AXD6001"),
            check_reqwest_client_inside_handler,
        )
        .opt_in(),
        source_file_scan_rule(
            reqwest_client_without_timeout::spec("AXD6002"),
            check_reqwest_client_without_timeout,
        )
        .opt_in(),
    ]
}

pub(super) fn errors_rules() -> Vec<RuleDefinition> {
    vec![
        handler_body_rule(
            HandlerRule::Unwrap.spec("AXD8002"),
            check_unwrap_inside_handler,
        )
        .opt_in(),
        handler_body_rule(
            HandlerRule::Placeholder.spec("AXD8003"),
            check_todo_inside_handler,
        ),
        handler_body_rule(
            HandlerRule::Panic.spec(PANIC_IN_HANDLER),
            check_panic_inside_handler,
        ),
    ]
}

pub(super) fn check_pool_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        HandlerRule::DatabasePool,
        "Creating a database pool per request prevents connection reuse.",
        "Create the pool at startup and share it through Axum's `State` extractor.",
    )
}

pub(super) fn check_reqwest_client_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        HandlerRule::HttpClient,
        "Each new `reqwest::Client` creates a separate connection pool.",
        "Build the client at startup and share it through Axum's `State` extractor.",
    )
}

pub(super) fn check_reqwest_client_without_timeout(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut findings = context
        .project
        .source_index
        .production_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| reqwest_client_without_timeout::check(metadata, file, syntax))
        .collect::<Vec<_>>();
    if !findings.is_empty() {
        classify_clients(context.project, &mut findings);
    }
    findings
}

pub(super) fn check_unwrap_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        HandlerRule::Unwrap,
        "`unwrap` and `expect` can panic on `None` or `Err`.",
        "Handle the failure or return an error that implements `IntoResponse`.",
    )
}

pub(super) fn check_todo_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        HandlerRule::Placeholder,
        "`todo!` and `unimplemented!` panic when a request reaches them.",
        "Implement this branch or return `StatusCode::NOT_IMPLEMENTED`.",
    )
}

pub(super) fn check_panic_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        HandlerRule::Panic,
        "`panic!` can end the request before the handler sends a response.",
        "Return an error that implements `IntoResponse`.",
    )
}
