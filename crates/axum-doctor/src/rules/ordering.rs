use std::collections::BTreeMap;

use web_doctor_core::{Category, Confidence, Diagnostic, Severity, SourceSpan};

use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{base, source_file_scan_rule, RuleSpec};
use super::inbound::{Placement, Rejection, Route};

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3007",
                title: "Rejecting layer outside CORS",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["middleware", "cors"],
                explanation: "Responses from a layer outside `CorsLayer` have no CORS headers, so browsers hide their status.",
                remediation: "Apply `CorsLayer` after these layers, or list it before them in `ServiceBuilder`.",
            },
            check_rejection_outside_cors,
        )
        .opt_in(),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3010",
                title: "Router call without effect",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["router", "middleware"],
                explanation: "Reports path normalization applied after routing and 405 fallbacks set before their routes.",
                remediation: "Wrap the finished router in `NormalizePathLayer`. Call `method_not_allowed_fallback` after the last route.",
            },
            check_router_call_without_effect,
        )
        .opt_in(),
    ]
}

type Location = (String, String, usize, usize);

fn location(package: &str, span: &SourceSpan) -> Location {
    (
        package.to_owned(),
        span.file.to_string(),
        span.line,
        span.column,
    )
}

fn placements<'a>(
    context: &'a RuleContext<'_, '_>,
) -> impl Iterator<Item = (&'a str, &'a Route, &'a Placement)> {
    context.project.services().iter().flat_map(|service| {
        service.routes.iter().flat_map(move |route| {
            route
                .placements
                .iter()
                .map(move |placement| (service.package.as_str(), route, placement))
        })
    })
}

fn check_rejection_outside_cors(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut findings = BTreeMap::<Location, (&SourceSpan, Vec<&Rejection>)>::new();
    for (package, _, placement) in placements(context) {
        let Some((cors, outside)) = placement.rejections_outside_cors() else {
            continue;
        };
        let (_, rejections) = findings
            .entry(location(package, cors))
            .or_insert((cors, Vec::new()));
        for rejection in outside {
            if !rejections.contains(&rejection) {
                rejections.push(rejection);
            }
        }
    }
    findings
        .into_iter()
        .map(|((package, file, line, _), (cors, rejections))| {
            let layers = rejections
                .iter()
                .map(|rejection| format!("`{}` ({})", rejection.layer, rejection.status))
                .collect::<Vec<_>>()
                .join(", ");
            let locations = rejections
                .iter()
                .map(|Rejection { layer, span, .. }| {
                    format!("{layer} ({}:{})", span.file, span.line)
                })
                .collect::<Vec<_>>()
                .join(", ");
            base(metadata)
                .fingerprint(format!("AXD3007:{package}:{file}:{line}"))
                .package(package)
                .span(cors.clone())
                .message(format!(
                    "Responses from these layers outside `CorsLayer` have no CORS headers: {layers}."
                ))
                .evidence("outer_layers", locations)
                .help(metadata.remediation)
                .build()
        })
        .collect()
}

fn check_router_call_without_effect(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut findings = BTreeMap::<Location, Diagnostic>::new();
    for (package, route, placement) in placements(context) {
        let normalizer = placement.late_normalizer().map(|span| {
            (
                span,
                "`NormalizePathLayer` runs after routing here, so it cannot change which route matches."
                    .to_owned(),
                "Wrap the finished router instead: `NormalizePathLayer::trim_trailing_slash().layer(app)`.",
            )
        });
        let fallback = placement.missed_method_fallback().map(|span| {
            (
                span,
                format!(
                    "`method_not_allowed_fallback` does not cover `{}`, which is added later.",
                    route.path.as_ref().unwrap_or(&route.label)
                ),
                "Call `method_not_allowed_fallback` after the last route.",
            )
        });
        for (span, message, help) in normalizer.into_iter().chain(fallback) {
            findings.entry(location(package, span)).or_insert_with(|| {
                base(metadata)
                    .package(package)
                    .span(span.clone())
                    .message(message)
                    .evidence(
                        "route",
                        format!("{} ({}:{})", route.label, route.span.file, route.span.line),
                    )
                    .help(help)
                    .fingerprint(format!("AXD3010:{package}:{}:{}", span.file, span.line))
                    .build()
            });
        }
    }
    findings.into_values().collect()
}
