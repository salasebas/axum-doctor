use std::collections::BTreeSet;

use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::cors::cors_policies;
use super::helpers::{
    base, missing_package_pattern, package, source_file_scan_rule, source_range, RuleSpec,
};
use super::inbound::{Coverage, Service, Wait};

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
                explanation: "The package defines routes but has no visible reference to `TraceLayer` or `tower_http::trace`.",
                remediation: "Add `tower_http::trace::TraceLayer::new_for_http()` to the router.",
            },
            check_missing_trace_layer,
        ).opt_in(),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3002",
                title: "Missing request ID middleware",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "observability"],
                explanation: "The package defines routes but has no recognized request ID middleware.",
                remediation: "Set and propagate request IDs, or disable this rule if an upstream service handles them.",
            },
            check_missing_request_id,
        ).opt_in(),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3003",
                title: "Missing request timeout",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "timeout"],
                explanation: "A served or exported route reads the request body or awaits work without a confirmed request timeout.",
                remediation: "Apply `tower_http::timeout::TimeoutLayer` after registering the last route it should cover.",
            },
            check_missing_timeout,
        ).opt_in(),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3004",
                title: "Missing request body limit",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "security"],
                explanation: "A route disables Axum's default body limit without a replacement, or the analyzer cannot verify the limit.",
                remediation: "Keep the default limit, set `DefaultBodyLimit::max(bytes)`, or apply `RequestBodyLimitLayer`.",
            },
            check_missing_body_limit,
        ).opt_in(),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3005",
                title: "Permissive CORS in production",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["middleware", "security", "cors"],
                explanation: "A CORS policy allows all origins, methods, or headers in a production-like profile.",
                remediation: "Allow only the origins, methods, and headers your browser clients need.",
            },
            check_permissive_cors,
        ).opt_in(),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3006",
                title: "CORS credentials with wildcard origin",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["middleware", "security", "cors"],
                explanation: "Browsers reject credentialed CORS responses with a wildcard origin.",
                remediation: "Start with `CorsLayer::new()` and explicit allowlists, or disable credentials.",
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
        &[
            "TraceLayer::new_for_http",
            "tower_http::trace",
            "TraceLayer",
        ],
        "Found no reference to `TraceLayer` or `tower_http::trace`.",
        "Add `tower_http::trace::TraceLayer::new_for_http()` to the router.",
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
        "No request ID middleware found in this package.",
        "Use `SetRequestIdLayer` to assign request IDs and `PropagateRequestIdLayer` to return them in responses.",
        "AXD3002",
        "missing-request-id",
    )
}

pub(super) fn check_missing_timeout(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .services()
        .iter()
        .filter_map(|service| timeout_diagnostic(metadata, service))
        .collect()
}

fn timeout_diagnostic(metadata: &RuleMetadata, service: &Service) -> Option<Diagnostic> {
    let (missing, unresolved): (Vec<_>, Vec<_>) = service
        .routes
        .iter()
        .filter(|route| route.wait.is_some() && route.coverage != Coverage::Covered)
        .partition(|route| route.coverage == Coverage::Missing);
    let (severity, prefix, routes) = if missing.is_empty() {
        (
            Severity::Info,
            "Could not verify a request timeout for",
            &unresolved,
        )
    } else {
        (
            metadata.default_severity,
            "No request timeout middleware covers",
            &missing,
        )
    };
    let route = routes.iter().copied().min_by_key(|route| {
        (
            !route.label.starts_with('/'),
            !matches!(route.wait, Some(Wait::Body(_))),
        )
    })?;
    let reason = route.wait.as_ref()?.reason();
    let message = format!(
        "{prefix} `{}`. This route can wait because {reason}.",
        route.label
    );
    let mut seen = BTreeSet::new();
    let locations = std::iter::once(route)
        .chain(routes.iter().copied())
        .map(|route| format!("{} ({}:{})", route.label, route.span.file, route.span.line))
        .filter(|location| seen.insert(location.clone()))
        .collect::<Vec<_>>();

    let mut diagnostic = base(metadata)
        .severity(severity)
        .package(service.package.clone())
        .span(service.span.clone())
        .message(message)
        .evidence("routes", listed(locations.into_iter()));
    let reasons = unresolved
        .iter()
        .filter_map(|route| match &route.coverage {
            Coverage::Unresolved(reason) => Some(reason.clone()),
            Coverage::Missing | Coverage::Covered => None,
        })
        .collect::<BTreeSet<_>>();
    if !reasons.is_empty() {
        diagnostic = diagnostic.evidence("unresolved", listed(reasons.into_iter()));
    }
    Some(
        diagnostic
            .help("Apply `tower_http::timeout::TimeoutLayer` after registering the last route it should cover.")
            .fingerprint(format!(
                "AXD3003:{}:{}:{}",
                service.package, service.span.file, service.span.line
            ))
            .build(),
    )
}

fn listed(items: impl ExactSizeIterator<Item = String>) -> String {
    const SHOWN: usize = 5;
    let hidden = items.len().saturating_sub(SHOWN);
    let mut items = items.take(SHOWN).collect::<Vec<_>>();
    if hidden > 0 {
        items.push(format!("{hidden} more"));
    }
    items.join(", ")
}

pub(super) fn check_missing_body_limit(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .services()
        .iter()
        .filter_map(|service| {
            let package =
                package(context.project, &service.package).filter(|p| p.depends_on_axum)?;
            body_limit_diagnostic(metadata, service, package.axum_version.as_ref())
        })
        .collect()
}

fn body_limit_diagnostic(
    metadata: &RuleMetadata,
    service: &Service,
    axum: Option<&semver::Version>,
) -> Option<Diagnostic> {
    let mut missing = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    for route in &service.routes {
        for method in &route.methods {
            let label = || {
                format!(
                    "{} {} ({}:{})",
                    method.name, route.label, route.span.file, route.span.line
                )
            };
            match method.coverage(axum) {
                Coverage::Missing => {
                    missing.insert(label());
                }
                Coverage::Unresolved(reason) => {
                    unresolved.insert(format!("{} ({reason})", label().trim_start()));
                }
                Coverage::Covered => {}
            }
        }
    }
    let mut diagnostic = base(metadata)
        .package(service.package.clone())
        .span(service.span.clone());
    if !missing.is_empty() {
        diagnostic = diagnostic
            .message("These routes disable Axum's default request body limit without a replacement.")
            .evidence("routes", listed(missing.into_iter()))
            .help("Keep the default limit, set `DefaultBodyLimit::max(bytes)`, or apply `RequestBodyLimitLayer`.");
    } else if !unresolved.is_empty() {
        diagnostic = diagnostic
            .severity(Severity::Info)
            .message("Could not verify a request body limit for these routes.")
            .help("Check whether the extractor or middleware limits the number of bytes the handler can read.");
    } else {
        return None;
    }
    if !unresolved.is_empty() {
        diagnostic = diagnostic.evidence("unresolved", listed(unresolved.into_iter()));
    }
    Some(
        diagnostic
            .fingerprint(format!(
                "AXD3004:{}:{}:{}",
                service.package, service.span.file, service.span.line
            ))
            .build(),
    )
}

pub(super) fn check_permissive_cors(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    if !context.config.profile.is_production_like() {
        return Vec::new();
    }
    context
        .project
        .source_index
        .production_files()
        .flat_map(|file| {
            cors_policies(file)
                .into_iter()
                .filter(|policy| policy.is_permissive())
                .map(|policy| {
                    base(metadata)
                        .package(file.package.clone())
                        .range(source_range(file, policy.expression))
                        .message("This permissive CORS policy allows all origins, methods, or headers.")
                        .help("Allow only the origins, methods, and headers your browser clients need.")
                        .evidence("source", policy.constructor)
                        .build()
                })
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
        .production_files()
        .filter_map(|file| {
            let credentials = cors_policies(file)
                .into_iter()
                .filter_map(|policy| policy.wildcard_credentials())
                .min_by_key(|span| span.start())?;
            let mut range = source_range(file, credentials);
            range.fact = Some("allow_credentials(true)".to_string());
            Some((file, range))
        })
        .map(|(file, range)| {
            base(metadata)
                .package(file.package.clone())
                .range(range)
                .message("This policy combines CORS credentials with a wildcard origin.")
                .evidence("source", "allow_credentials(true) with wildcard origin")
                .help("Start with `CorsLayer::new()` and explicit allowlists, or disable credentials.")
                .fingerprint(format!(
                    "AXD3006:{}:{}:cors-credentials",
                    file.package, file.relative_path
                ))
                .build()
        })
        .collect()
}
