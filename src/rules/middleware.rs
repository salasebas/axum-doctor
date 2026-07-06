use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::{base, find_lines, first_pattern_range, missing_package_pattern};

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
