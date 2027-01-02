use crate::model::{Category, Confidence, Diagnostic, Severity, SourceFile};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};
use web_doctor_core::rust_rules::{remote_call_in_transaction, HandlerRule};

use super::empty_body::check_body_in_empty_response;
use super::helpers::{
    handler_body_diagnostics, handler_body_rule, source_file_scan_rule, RuleSpec,
};
use super::inbound::{request_functions, RemoteCalls};

pub(crate) const PANIC_IN_HANDLER: &str = "AXD8004";

pub(super) fn database_rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        handler_body_rule(
            HandlerRule::DatabasePool.spec("AXD5002"),
            check_pool_inside_handler,
        ),
        source_file_scan_rule(
            remote_call_in_transaction::spec("AXD5004"),
            check_remote_call_in_transaction,
        )
        .opt_in(),
    ]
}

pub(super) fn http_client_rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![handler_body_rule(
        HandlerRule::HttpClient.spec("AXD6001"),
        check_reqwest_client_inside_handler,
    )
    .opt_in()]
}

pub(super) fn errors_rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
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

pub(super) fn check_pool_inside_handler(
    context: &RuleContext<'_, '_>,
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

pub(super) fn check_remote_call_in_transaction(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let remote_calls = RemoteCalls::find(context.project.functions());
    context
        .project
        .source_index
        .production_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| {
            remote_call_in_transaction::check(metadata, file, syntax, |call| {
                remote_calls.contains(file.path, call)
            })
        })
        .collect()
}

pub(super) fn check_reqwest_client_inside_handler(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let uses_reqwest = context
        .project
        .source_index
        .production_files()
        .any(|file| file.text.contains("reqwest"));
    if !uses_reqwest {
        return Vec::new();
    }
    let mut functions = request_functions(context.project);
    functions
        .sort_by_key(|function| (&function.file.path, function.file.view, function.is_handler));
    functions
        .chunk_by(|left, right| {
            (&left.file.path, left.file.view, left.is_handler)
                == (&right.file.path, right.file.view, right.is_handler)
        })
        .filter_map(|group| {
            let (source, syntax) = group[0].file.parsed_source()?;
            let ranges = group
                .iter()
                .map(|function| function.range.clone())
                .collect::<Vec<_>>();
            let message = if group[0].is_handler {
                "Creating a `reqwest::Client` per request prevents connection reuse."
            } else {
                "A handler calls this function, which creates a new `reqwest::Client` each time. That prevents connection reuse."
            };
            let help = "Build the client at startup and share it through Axum's `State` extractor.";
            Some(HandlerRule::HttpClient.check(metadata, source, syntax, &ranges, message, help))
        })
        .flatten()
        .collect()
}

pub(super) fn check_unwrap_inside_handler(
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
    handler_body_diagnostics(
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

pub(super) fn check_todo_inside_handler(
    context: &RuleContext<'_, '_>,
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
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        HandlerRule::Panic,
        "`panic!` can end the request without a response.",
        "Return an error that implements `IntoResponse`.",
    )
}
