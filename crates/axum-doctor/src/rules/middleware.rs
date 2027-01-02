use std::collections::BTreeSet;

use web_doctor_core::{Category, Confidence, Diagnostic, Severity};
use web_doctor_engine::source_index::source_range;

use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::cors::applied_cors_policies;
use super::helpers::{base, location, source_file_scan_rule, RuleSpec};

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        source_file_scan_rule(
            RuleSpec {
                id: "AXD3006",
                title: "CORS credentials with a wildcard",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["middleware", "security", "cors"],
                explanation: "tower-http panics when a policy combines credentials with any origin, method, request header or exposed header.",
                remediation: "Disable credentials or use `CorsLayer::new()` with explicit origins, methods and headers.",
            },
            check_cors_credentials_wildcard,
        ),
    ]
}

pub(super) fn check_cors_credentials_wildcard(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let router_layers = context
        .project
        .route_index
        .routers
        .iter()
        .flat_map(|router| {
            let layers = router
                .router_layers
                .iter()
                .map(|layer| location(&layer.span));
            layers.chain(
                router
                    .route_layers
                    .iter()
                    .map(|layer| location(&layer.span)),
            )
        })
        .collect::<BTreeSet<_>>();
    context
        .project
        .source_index
        .production_files()
        .filter_map(|file| {
            let (credentials, policy) = applied_cors_policies(file, &router_layers)
                .into_iter()
                .filter_map(|policy| Some((policy.wildcard_credentials()?, policy)))
                .min_by_key(|(span, _)| span.start())?;
            let mut range = source_range(file, credentials);
            range.fact = Some("allow_credentials(true)".to_string());
            Some((
                file,
                range,
                policy.wildcards().collect::<Vec<_>>().join(", "),
            ))
        })
        .map(|(file, range, wildcards)| {
            base(metadata)
                .package(file.package.clone())
                .range(range)
                .message(format!(
                    "This policy panics because it combines CORS credentials with any {wildcards}."
                ))
                .evidence(
                    "source",
                    format!("allow_credentials(true) with any {wildcards}"),
                )
                .help(metadata.remediation)
                .fingerprint(format!(
                    "AXD3006:{}:{}:cors-credentials",
                    file.package, file.relative_path
                ))
                .build()
        })
        .collect()
}
