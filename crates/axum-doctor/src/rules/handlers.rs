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
        "A database pool appears to be created inside an Axum handler.",
        "Create pools once at startup and put them in AppState.",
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
        "A reqwest Client appears to be created inside an Axum handler.",
        "Create one reqwest Client at startup and share it through AppState.",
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
        "unwrap/expect was found inside an Axum handler.",
        "Return a typed error that implements IntoResponse instead of panicking the request task.",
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
        "todo!/unimplemented!() was found inside an Axum handler.",
        "Replace placeholder code before shipping the route.",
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
        "panic! was found inside an Axum handler.",
        "Return a typed error response instead of panicking from request handling code.",
    )
}
