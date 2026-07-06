use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::{base, handler_body_diagnostics};

pub(super) fn check_pool_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        &[
            "PgPool::connect",
            "MySqlPool::connect",
            "SqlitePool::connect",
            "Pool::connect",
            "PgPoolOptions::new().connect",
            "MySqlPoolOptions::new().connect",
            "SqlitePoolOptions::new().connect",
        ],
        "A database pool appears to be created inside an Axum handler.",
        "Create pools once at startup and put them in AppState.",
        "AXD5002",
        "pool-in-handler",
    )
}

pub(super) fn check_reqwest_client_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        &["reqwest::Client::new", "Client::new()", "Client::builder()"],
        "A reqwest Client appears to be created inside an Axum handler.",
        "Create one reqwest Client at startup and share it through AppState.",
        "AXD6001",
        "reqwest-client-in-handler",
    )
}

pub(super) fn check_reqwest_client_without_timeout(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .files
        .iter()
        .flat_map(|file| {
            file.functions
                .iter()
                .filter(|function| function.body.contains("Client::builder()"))
                .filter(|function| !function.body.contains(".timeout("))
                .map(|function| {
                    base(metadata)
                        .package(file.package.clone())
                        .span(file.span_at(function.start_line, 1))
                        .message("reqwest Client::builder() is used without a visible timeout.")
                        .evidence("function", function.name.clone())
                        .help("Set a client timeout so outbound calls cannot hang indefinitely.")
                        .fingerprint(format!(
                            "AXD6002:{}:{}:{}",
                            file.package, file.relative_path, function.name
                        ))
                        .build()
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

pub(super) fn check_unwrap_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        &[".unwrap()", ".expect("],
        "unwrap/expect was found inside an Axum handler.",
        "Return a typed error that implements IntoResponse instead of panicking the request task.",
        "AXD8002",
        "unwrap-in-handler",
    )
}

pub(super) fn check_todo_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        &["todo!()", "unimplemented!()"],
        "todo!/unimplemented!() was found inside an Axum handler.",
        "Replace placeholder code before shipping the route.",
        "AXD8003",
        "todo-in-handler",
    )
}

pub(super) fn check_panic_inside_handler(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        &["panic!("],
        "panic! was found inside an Axum handler.",
        "Return a typed error response instead of panicking from request handling code.",
        "AXD8004",
        "panic-in-handler",
    )
}
