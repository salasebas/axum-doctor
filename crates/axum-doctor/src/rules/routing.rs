mod build_panics;
mod path_conflicts;
mod path_patterns;

use std::collections::{BTreeMap, BTreeSet};

use semver::Version;
use web_doctor_core::{Category, Confidence, Diagnostic, Severity};
use web_doctor_engine::route_anchor;

use crate::route_index::canonicalize_route;
use crate::routes::{PathRegistration, RegistrationTarget};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use self::build_panics::check_router_build_panics;
use self::path_conflicts::conflicting_paths;
use self::path_patterns::{converts_braces, has_brace_capture, route_pattern, CaptureSyntax};
use super::authentication::check_application_without_auth;
use super::health::check_missing_health;
use super::helpers::{
    axum_version, base, handler_body_rule, route_index_rule, route_tree_rule, source_contains,
    RuleSpec,
};
use super::AXUM;

pub(crate) const MISSING_AUTHENTICATION: &str = "AXD9001";

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        route_index_rule(
            RuleSpec {
                id: "AXD2003",
                title: "Conflicting routes",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["router"],
                explanation: "Axum panics when two registrations on one router repeat a method or match the same path in conflicting ways.",
                remediation: "Register each method once per path and use the same capture name at each position. Change a literal segment to separate routes.",
            },
            check_duplicate_routes,
        ),
        route_index_rule(
            RuleSpec {
                id: "AXD2006",
                title: "Missing health endpoint",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["router", "deployment"],
                explanation: "Reports applications that run in a container without a health endpoint.",
                remediation: "Add a liveness endpoint such as `/health` or list the existing path in `detect.health_paths`.",
            },
            check_missing_health,
        ).opt_in(),
        route_index_rule(
            RuleSpec {
                id: "AXD2009",
                title: "Path capture syntax from another Axum version",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["router", "axum-0.8"],
                explanation: "Axum 0.8 captures path segments with braces. Earlier versions use `:id` and `*path`.",
                remediation: "Use `{id}` and `{*path}` with Axum 0.8 or later, and `:id` and `*path` with earlier versions.",
            },
            check_capture_syntax,
        ),
        route_tree_rule(
            RuleSpec {
                id: "AXD2011",
                title: "route_layer called on empty router",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["router", "middleware"],
                explanation: "`Router::route_layer` panics when the router has no routes.",
                remediation: "Register routes before calling `route_layer`. Use `Router::layer` to wrap a fallback.",
            },
            check_route_layer_empty,
        ),
        route_index_rule(
            RuleSpec {
                id: "AXD2012",
                title: "Router panics while it is built",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["router"],
                explanation: "Axum panics on paths without a leading slash, merged routers that both have a fallback and, since 0.8, nesting at the root.",
                remediation: "Start each path with `/`, keep one fallback per merged router and use `merge` instead of nesting at the root.",
            },
            check_router_build_panics,
        ),
    ]
}

pub(super) fn security_rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![handler_body_rule(
        RuleSpec {
            id: MISSING_AUTHENTICATION,
            title: "Mutating routes without authentication",
            category: Category::Security,
            severity: Severity::Warn,
            confidence: Confidence::Medium,
            tags: &["security", "auth"],
            explanation: "Reports applications that change data and have no recognized authentication in their source.",
            remediation: "Add authentication. If it exists, register its names in `detect.auth_extractors` or `detect.auth_middleware`, or list intentional public routes in `detect.public_paths`.",
        },
        check_application_without_auth,
    )
    .opt_in()]
}

pub(super) fn check_duplicate_routes(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let index = &context.project.route_index;
    let mut groups = BTreeMap::<_, Vec<&PathRegistration>>::new();
    for (router, registrations) in index.registrations.iter().enumerate() {
        for registration in registrations {
            let RegistrationTarget::Methods(methods) = &registration.target else {
                continue;
            };
            let syntax = CaptureSyntax::of(context, &registration.package);
            let pattern = route_pattern(&registration.path, syntax);
            for method in methods {
                groups
                    .entry((router, *method, pattern.clone()))
                    .or_default()
                    .push(registration);
            }
        }
    }

    groups
        .into_iter()
        .filter(|(_, registrations)| registrations.len() > 1)
        .filter_map(|((_, method, _), registrations)| {
            let first = registrations.first()?;
            let canonical_path = canonicalize_route(&first.path);
            Some(
                base(metadata)
                    .package(first.package.clone())
                    .span(first.span.clone())
                    .message(format!(
                        "This router registers `{} {canonical_path}` {} times.",
                        method.as_str(),
                        registrations.len()
                    ))
                    .evidence(
                        "route",
                        registrations
                            .iter()
                            .map(|registration| {
                                format!("{} {}", method.as_str(), registration.path)
                            })
                            .collect::<Vec<_>>()
                            .join(", "),
                    )
                    .help(metadata.remediation)
                    .fingerprint(route_anchor(method, &canonical_path))
                    .build(),
            )
        })
        .chain(conflicting_paths(context, metadata))
        .collect()
}

pub(super) fn check_capture_syntax(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .route_index
        .routes
        .iter()
        .filter_map(|route| {
            let version = axum_version(context.project, &route.package)?;
            let (message, help) = if *version >= Version::new(0, 8, 0) {
                let is_legacy = route.path.contains("/:") || route.path.contains("/*");
                if !is_legacy || source_contains(context, &route.package, ".without_v07_checks()") {
                    return None;
                }
                (
                    format!(
                        "Route `{}` uses Axum 0.7 capture syntax with Axum 0.8 or later.",
                        route.path
                    ),
                    "Replace `:id` with `{id}` and `*path` with `{*path}`. Use `.without_v07_checks()` only for literal prefixes.",
                )
            } else {
                if !has_brace_capture(&route.path) || converts_braces(context, &route.package) {
                    return None;
                }
                let result = if route.path.contains("/{*") {
                    "panics on it"
                } else {
                    "matches the braces literally"
                };
                (
                    format!(
                        "Route `{}` uses Axum 0.8 capture syntax, but Axum {version} {result}.",
                        route.path
                    ),
                    "Replace `{id}` with `:id` and `{*path}` with `*path`, or upgrade to Axum 0.8.",
                )
            };
            Some(
                base(metadata)
                    .package(route.package.clone())
                    .span(route.span.clone())
                    .message(message)
                    .evidence("route", route.path.clone())
                    .help(help)
                    .fingerprint(route_anchor(route.method, &route.canonical_path))
                    .build(),
            )
        })
        .collect()
}

pub(super) fn check_route_layer_empty(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut seen = BTreeSet::new();
    for package in context.project.workspace.selected_with(AXUM) {
        for layer in context
            .project
            .route_index
            .package_route_layers(&package.name)
        {
            if layer.routes_before == 0
                && layer.confidence == Confidence::High
                && seen.insert((
                    package.name.clone(),
                    layer.span.file.clone(),
                    layer.span.line,
                ))
            {
                diagnostics.push(
                    base(metadata)
                        .package(package.name.clone())
                        .span(layer.span.clone())
                        .message("`route_layer` will panic because this router has no routes yet.")
                        .evidence("route_layer", layer.layer.clone())
                        .help(metadata.remediation)
                        .fingerprint(format!(
                            "AXD2011:{}:{}:{}",
                            package.name, layer.span.file, layer.span.line
                        ))
                        .build(),
                );
            }
        }
    }
    diagnostics
}
