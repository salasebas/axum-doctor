use std::collections::BTreeMap;

use web_doctor_core::{Category, Confidence, Diagnostic, DiagnosticBuilder, Severity, SourceSpan};

use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{axum_version, base, source_file_scan_rule, RuleSpec};
use super::inbound::{rebuilt_forms, RebuiltForm, Service};
use super::AXUM;

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3008",
                title: "Upload limit above the default body limit",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "uploads"],
                explanation: "Reports multipart uploads whose own size limit exceeds the 2 MiB Axum still enforces.",
                remediation: "Set `DefaultBodyLimit::max(bytes)` on the upload route to at least the size the handler accepts.",
            },
            check_upload_limit,
        ),
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3009",
                title: "Oversized upload reported as a bad request",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["middleware", "uploads"],
                explanation: "Reports handlers that turn every `MultipartError` into status 400, including the 413 for an oversized body.",
                remediation: "Return the status from `MultipartError::status()` or convert the error with `into_response()`.",
            },
            check_hidden_rejection,
        )
        .opt_in(),
    ]
}

fn axum_services<'a, 'p>(
    context: &'a RuleContext<'a, 'p>,
) -> impl Iterator<Item = &'a Service> + use<'a, 'p> {
    context.project.services().iter().filter(|service| {
        context
            .project
            .workspace
            .package(&service.package)
            .is_some_and(|package| package.depends_on(AXUM))
    })
}

fn check_upload_limit(context: &RuleContext<'_, '_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    let mut uploads = BTreeMap::new();
    let reads_forms = context
        .project
        .source_index
        .production_files()
        .any(|file| file.text.contains("Multipart"));
    if !reads_forms {
        return Vec::new();
    }
    for service in axum_services(context) {
        if !has_default_limit(context, &service.package) {
            continue;
        }
        for route in &service.routes {
            for limit in route.methods.iter().filter_map(|m| m.limit_above_default()) {
                let message = format!(
                    "The handler for `{}` accepts up to {limit} bytes, but Axum rejects bodies over 2 MiB.",
                    route.label
                );
                uploads.entry(position(&route.span)).or_insert_with(|| {
                    upload_diagnostic(metadata, &service.package, &route.span, message, limit)
                        .help(metadata.remediation)
                        .build()
                });
            }
        }
    }
    for form in rebuilt_forms(context.project.analysis.functions()) {
        let RebuiltForm {
            package,
            span,
            own_limit,
        } = form;
        if has_default_limit(context, &package) {
            let message = format!(
                "This form accepts up to {own_limit} bytes, but the rebuilt request falls back to Axum's 2 MiB limit."
            );
            uploads.entry(position(&span)).or_insert_with(|| {
                upload_diagnostic(metadata, &package, &span, message, own_limit)
                    .help("Extract `Multipart` from the original request, or copy its extensions, and set `DefaultBodyLimit::max(bytes)` on the route.")
                    .build()
            });
        }
    }
    uploads.into_values().collect()
}

fn upload_diagnostic(
    metadata: &RuleMetadata,
    package: &str,
    span: &SourceSpan,
    message: String,
    limit: u64,
) -> DiagnosticBuilder {
    base(metadata)
        .package(package.to_owned())
        .span(span.clone())
        .message(message)
        .evidence("handler_limit", limit.to_string())
}

fn has_default_limit(context: &RuleContext<'_, '_>, name: &str) -> bool {
    axum_version(context.project, name)
        .is_some_and(|version| version.major == 0 && matches!(version.minor, 7 | 8))
}

fn check_hidden_rejection(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut findings = BTreeMap::new();
    for service in axum_services(context) {
        for route in &service.routes {
            for span in route.methods.iter().filter_map(|m| m.hidden_rejection()) {
                findings.entry(position(span)).or_insert_with(|| {
                    base(metadata)
                        .package(service.package.clone())
                        .span(span.clone())
                        .message(
                            "An upload over the body limit gets status 400 here instead of 413.",
                        )
                        .evidence("route", route.label.clone())
                        .help(metadata.remediation)
                        .build()
                });
            }
        }
    }
    findings.into_values().collect()
}

fn position(span: &SourceSpan) -> (String, usize, usize) {
    (span.file.to_string(), span.line, span.column)
}
