use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{
    base, handler_body_diagnostics, handler_body_rule, source_file_scan_rule, RuleSpec,
};

pub(super) fn database_rules() -> Vec<RuleDefinition> {
    vec![handler_body_rule(
        RuleSpec {
            id: "AXD5002",
            title: "Pool created inside handler",
            category: Category::Database,
            severity: Severity::Error,
            confidence: Confidence::High,
            tags: &["database", "sqlx"],
            explanation: "Reports database pool construction inside route handlers.",
            remediation: "Construct database pools during application startup and inject shared state into handlers.",
        },
        check_pool_inside_handler,
    )]
}

pub(super) fn http_client_rules() -> Vec<RuleDefinition> {
    vec![
        handler_body_rule(
            RuleSpec {
                id: "AXD6001",
                title: "reqwest Client created inside handler",
                category: Category::HttpClient,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["http-client", "reqwest"],
                explanation: "Reports reqwest Client construction inside route handlers.",
                remediation: "Construct and reuse reqwest clients during application startup or shared state initialization.",
            },
            check_reqwest_client_inside_handler,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD6002",
                title: "reqwest client without timeout",
                category: Category::HttpClient,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["http-client", "reqwest"],
                explanation: "Reports reqwest client builders that do not appear to configure a timeout.",
                remediation: "Configure explicit reqwest timeouts appropriate for outbound dependencies.",
            },
            check_reqwest_client_without_timeout,
        ),
    ]
}

pub(super) fn errors_rules() -> Vec<RuleDefinition> {
    vec![
        handler_body_rule(
            RuleSpec {
                id: "AXD8002",
                title: "unwrap/expect in handler",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports unwrap or expect calls inside route handlers.",
                remediation: "Return structured errors from handlers instead of panicking on unwrap or expect.",
            },
            check_unwrap_inside_handler,
        ),
        handler_body_rule(
            RuleSpec {
                id: "AXD8003",
                title: "todo/unimplemented in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports todo or unimplemented macros inside route handlers.",
                remediation: "Replace placeholders with implemented behavior before exposing the route.",
            },
            check_todo_inside_handler,
        ),
        handler_body_rule(
            RuleSpec {
                id: "AXD8004",
                title: "panic in handler or service",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports panic calls inside route handlers or service-like functions.",
                remediation: "Return typed errors or fallback responses instead of panicking in request paths.",
            },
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
