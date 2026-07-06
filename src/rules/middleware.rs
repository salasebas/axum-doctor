use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{
    base, find_lines, first_pattern_range, missing_package_pattern, source_file_scan_rule, RuleSpec,
};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3001",
                title: "Missing TraceLayer",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["middleware", "observability"],
                explanation: "Reports applications that do not appear to install TraceLayer middleware.",
                remediation: "Install TraceLayer or equivalent request tracing middleware.",
            },
            check_missing_trace_layer,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3002",
                title: "Missing request ID middleware",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "observability"],
                explanation: "Reports applications that do not appear to install request ID middleware.",
                remediation: "Install request ID middleware or configure the rule off when IDs are injected upstream.",
            },
            check_missing_request_id,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3003",
                title: "Missing request timeout",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "timeout"],
                explanation: "Reports applications that do not appear to install request timeout middleware.",
                remediation: "Install request timeout middleware with a production-appropriate duration.",
            },
            check_missing_timeout,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3004",
                title: "Missing request body limit",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "security"],
                explanation: "Reports applications that do not appear to install request body limit middleware.",
                remediation: "Install a request body limit for browser-facing or untrusted request bodies.",
            },
            check_missing_body_limit,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3005",
                title: "Permissive CORS in production",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["middleware", "security", "cors"],
                explanation: "Reports permissive CORS configuration in production-like profiles.",
                remediation: "Configure explicit allowed origins, methods, and headers for browser-facing APIs.",
            },
            check_permissive_cors,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3006",
                title: "CORS credentials with wildcard origin",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["middleware", "security", "cors"],
                explanation: "Reports CORS policies that combine wildcard origins with credentials.",
                remediation: "Use explicit origins when credentials are allowed, or disable credentialed CORS.",
            },
            check_cors_credentials_wildcard,
        ),
    ]
}

pub(super) fn check_missing_trace_layer(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    missing_package_pattern(
        context,
        metadata,
        &["TraceLayer::new_for_http", "tower_http::trace", "TraceLayer"],
        "No TraceLayer or tower-http trace middleware was detected.",
        "Add `tower_http::trace::TraceLayer::new_for_http()` or an equivalent request tracing layer.",
        "AXD3001",
        "missing-tracelayer",
    )
}

pub(super) fn check_missing_request_id(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    missing_package_pattern(
        context,
        metadata,
        &["SetRequestIdLayer", "PropagateRequestIdLayer", "RequestId"],
        "No request ID middleware was detected.",
        "Add SetRequestIdLayer/PropagateRequestIdLayer or an equivalent request correlation mechanism.",
        "AXD3002",
        "missing-request-id",
    )
}

pub(super) fn check_missing_timeout(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    missing_package_pattern(
        context,
        metadata,
        &["TimeoutLayer", ".timeout(", "HandleErrorLayer"],
        "No request timeout middleware was detected.",
        "Add a TimeoutLayer or equivalent timeout policy around inbound requests.",
        "AXD3003",
        "missing-timeout",
    )
}

pub(super) fn check_missing_body_limit(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    missing_package_pattern(
        context,
        metadata,
        &["DefaultBodyLimit", "RequestBodyLimitLayer", "BodyLimit"],
        "No request body limit was detected.",
        "Set a DefaultBodyLimit or RequestBodyLimitLayer for APIs accepting JSON or uploads.",
        "AXD3004",
        "missing-body-limit",
    )
}

pub(super) fn check_permissive_cors(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    if !context.config.profile.is_production_like() {
        return Vec::new();
    }
    find_lines(context, |line| {
        line.contains("CorsLayer::permissive()")
            || line.contains("allow_origin(Any)")
            || line.contains("allow_methods(Any)")
            || line.contains("allow_headers(Any)")
    })
    .into_iter()
    .map(|(file, line, text)| {
        base(metadata)
            .package(file.package.clone())
            .span(file.span_at(line, 1))
            .message("A permissive CORS policy was detected in a production-like profile.")
            .evidence("source", text.trim())
            .help(
                "Configure explicit allowed origins, methods and headers for browser-facing APIs.",
            )
            .fingerprint(format!(
                "AXD3005:{}:{}:{line}",
                file.package, file.relative_path
            ))
            .build()
    })
    .collect()
}

pub(super) fn check_cors_credentials_wildcard(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .source_index
        .files
        .iter()
        .filter(|file| {
            file.text.contains("allow_credentials(true)")
                && (file.text.contains("allow_origin(Any)")
                    || file.text.contains("CorsLayer::permissive()"))
        })
        .map(|file| {
            base(metadata)
                .package(file.package.clone())
                .range(first_pattern_range(file, "allow_credentials(true)"))
                .message("CORS credentials are enabled with a wildcard/permissive origin policy.")
                .evidence("source", "allow_credentials(true) with wildcard origin")
                .help("Browsers reject many wildcard+credentials combinations; configure exact origins when credentials are needed.")
                .fingerprint(format!("AXD3006:{}:{}:cors-credentials", file.package, file.relative_path))
                .build()
        })
        .collect()
}
