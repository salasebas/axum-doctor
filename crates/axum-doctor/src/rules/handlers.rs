use web_doctor_core::rust_rules::{remote_call_in_transaction, HandlerRule};
use web_doctor_core::{Category, Confidence, Diagnostic, Severity};
use web_doctor_engine::checks::{self, blocking_work, response_status};

use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::empty_body::check_body_in_empty_response;
use super::helpers::{handler_body_rule, source_file_scan_rule, RuleSpec};

pub(crate) const PANIC_IN_HANDLER: &str = "AXD8004";

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        handler_body_rule(
            blocking_work::spec(
                "AXD1005",
                "Move the blocking work into `tokio::task::spawn_blocking`, or use an async API.",
            ),
            check_blocking_work,
        )
        .opt_in(),
        handler_body_rule(
            HandlerRule::DatabasePool.spec("AXD5002"),
            check_pool_inside_handler,
        ),
        source_file_scan_rule(
            remote_call_in_transaction::spec("AXD5004"),
            check_remote_call_in_transaction,
        )
        .opt_in(),
        handler_body_rule(
            HandlerRule::HttpClient.spec("AXD6001"),
            check_reqwest_client_inside_handler,
        )
        .opt_in(),
        source_file_scan_rule(response_status::spec("AXD6003"), check_response_status).opt_in(),
        handler_body_rule(
            HandlerRule::Unwrap.spec("AXD8002"),
            check_unwrap_inside_handler,
        )
        .opt_in(),
        handler_body_rule(
            HandlerRule::Placeholder.spec("AXD8003"),
            check_todo_inside_handler,
        )
        .before_release(),
        handler_body_rule(
            HandlerRule::Panic.spec(PANIC_IN_HANDLER),
            check_panic_inside_handler,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD8006",
                title: "Body in a 204 or 304 response",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["errors", "http"],
                explanation: "Reports 204 and 304 responses that are built with a body.",
                remediation: "Return only the status, or use a status that allows a body.",
            },
            check_body_in_empty_response,
        ),
    ]
}

fn check_blocking_work(context: &RuleContext<'_, '_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    let project = context.project;
    blocking_work::check(
        metadata,
        project.analysis,
        "tokio::task::spawn_blocking",
        || project.request_handlers(),
    )
}

fn check_remote_call_in_transaction(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    checks::handlers::check_transactions(metadata, context.project.analysis)
}

fn check_reqwest_client_inside_handler(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let project = context.project;
    checks::handlers::check_http_clients(
        metadata,
        project.analysis,
        "Build the client at startup and share it through Axum's `State` extractor.",
        || project.request_handlers(),
    )
}

fn check_response_status(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    response_status::check(metadata, context.project.analysis)
}

fn check_handlers(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
    rule: HandlerRule,
    message: &str,
    help: &str,
) -> Vec<Diagnostic> {
    let project = context.project;
    checks::handlers::check(metadata, project, &project.handlers, rule, message, help)
}

fn check_pool_inside_handler(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    check_handlers(
        context,
        metadata,
        HandlerRule::DatabasePool,
        "Creating a database pool per request prevents connection reuse.",
        "Create the pool at startup and share it through Axum's `State` extractor.",
    )
}

fn check_unwrap_inside_handler(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let routers = &context.project.route_index.routers;
    let catches_panics = routers
        .iter()
        .flat_map(|router| {
            let layers = router.router_layers.iter().map(|layer| &layer.layer);
            layers.chain(router.route_layers.iter().map(|layer| &layer.layer))
        })
        .any(|layer| layer.contains("CatchPanicLayer"));
    check_handlers(
        context,
        metadata,
        HandlerRule::Unwrap,
        if catches_panics {
            "The handler panics when this awaited call fails. `CatchPanicLayer` turns the panic into a 500 response on the routes it covers."
        } else {
            "The handler panics when this awaited call fails, so the client gets no response."
        },
        "Return an error that implements `IntoResponse`, for example with `?`.",
    )
}

fn check_todo_inside_handler(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    check_handlers(
        context,
        metadata,
        HandlerRule::Placeholder,
        "`todo!` and `unimplemented!` panic when a request reaches them.",
        "Implement this branch or return `StatusCode::NOT_IMPLEMENTED`.",
    )
}

fn check_panic_inside_handler(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    check_handlers(
        context,
        metadata,
        HandlerRule::Panic,
        "`panic!` can end the request without a response.",
        "Return an error that implements `IntoResponse`.",
    )
}
