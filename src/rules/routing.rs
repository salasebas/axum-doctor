use semver::Version;
use std::collections::{BTreeMap, BTreeSet};

use crate::config::RuntimeKind;
use crate::model::{Category, Confidence, Diagnostic, HttpMethod, RouteIndex, RouteInfo, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{
    base, handler_body_rule, handler_has_auth_marker, package, path_matches_public, route_count,
    route_index_rule, route_tree_rule, selected_axum_packages, source_contains, RuleSpec,
};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        route_index_rule(
            RuleSpec {
                id: "AXD2001",
                title: "Missing fallback handler",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["router"],
                explanation: "Reports routers without a fallback handler.",
                remediation: "Register a fallback handler that returns a controlled 404 or error response.",
            },
            check_missing_fallback,
        ),
        route_index_rule(
            RuleSpec {
                id: "AXD2003",
                title: "Duplicate route",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["router"],
                explanation: "Reports duplicate routes by package, HTTP method, and canonical path.",
                remediation: "Remove or rename duplicate route registrations so each method and canonical path is unique.",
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
                explanation: "Reports applications without an obvious health endpoint.",
                remediation: "Add a health endpoint or configure the rule off when another health signal is used.",
            },
            check_missing_health,
        ),
        route_index_rule(
            RuleSpec {
                id: "AXD2007",
                title: "Missing readiness endpoint",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["router", "deployment"],
                explanation: "Reports applications without an obvious readiness endpoint.",
                remediation: "Add a readiness endpoint or configure the rule off when readiness is handled outside Axum.",
            },
            check_missing_readiness,
        ),
        route_index_rule(
            RuleSpec {
                id: "AXD2009",
                title: "Legacy path capture syntax under Axum >= 0.8",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["router", "axum-0.8"],
                explanation: "Reports legacy Axum path capture syntax when resolved dependencies include Axum 0.8 or newer.",
                remediation: "Rewrite legacy :id and *path captures to Axum 0.8 brace syntax.",
            },
            check_legacy_route_syntax,
        ),
        route_tree_rule(
            RuleSpec {
                id: "AXD2010",
                title: "Layer applied before later routes",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["router", "middleware"],
                explanation: "Reports router layers that are applied before later routes are registered.",
                remediation: "Move route-specific layers after the routes they should wrap or apply middleware at the intended router scope.",
            },
            check_layer_before_later_routes,
        ),
        route_tree_rule(
            RuleSpec {
                id: "AXD2011",
                title: "route_layer called on empty router",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["router", "middleware"],
                explanation: "Reports route_layer calls on routers with no routes.",
                remediation: "Call route_layer after at least one route is registered or use layer for router-wide middleware.",
            },
            check_route_layer_empty,
        ),
    ]
}

pub(super) fn security_rules() -> Vec<RuleDefinition> {
    vec![handler_body_rule(
        RuleSpec {
            id: "AXD9001",
            title: "Mutating route without auth marker",
            category: Category::Security,
            severity: Severity::Warn,
            confidence: Confidence::Medium,
            tags: &["security", "auth"],
            explanation: "Reports mutating routes without configured authentication markers.",
            remediation: "Add a configured auth extractor or auth middleware to mutating routes.",
        },
        check_mutating_route_without_auth,
    )]
}

pub(super) fn check_missing_fallback(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter(|package| {
            !context
                .project
                .route_index
                .package_has_fallback(&package.name)
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("Routes were detected, but no Router::fallback handler was found.")
                .evidence("route_index", "routes without .fallback(...)")
                .help("Add a consistent 404 fallback, especially for JSON APIs.")
                .fingerprint(format!("AXD2001:{}:missing-fallback", package.name))
                .build()
        })
        .collect()
}

pub(super) fn check_duplicate_routes(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let referenced_router_ids = context
        .project
        .route_index
        .routers
        .iter()
        .flat_map(|router| {
            router
                .nested
                .iter()
                .filter_map(|edge| edge.child_router_id.as_ref())
                .chain(
                    router
                        .merges
                        .iter()
                        .filter_map(|edge| edge.child_router_id.as_ref()),
                )
        })
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut groups: BTreeMap<(String, String, HttpMethod, String), Vec<&RouteInfo>> =
        BTreeMap::new();
    for route in &context.project.route_index.routes {
        let router_context =
            effective_router_context(&context.project.route_index, route, &referenced_router_ids);
        groups
            .entry((
                route.package.clone(),
                router_context,
                route.method,
                route.canonical_path.clone(),
            ))
            .or_default()
            .push(route);
    }

    groups
        .into_values()
        .filter(|routes| routes.len() > 1)
        .filter_map(|routes| {
            let route = routes.first()?;
            Some(
                base(metadata)
                    .package(route.package.clone())
                    .span(route.span.clone())
                    .message(format!(
                        "{} {} is defined {} times after route canonicalization.",
                        route.method.as_str(),
                        route.canonical_path,
                        routes.len()
                    ))
                    .evidence(
                        "route",
                        routes
                            .iter()
                            .map(|route| format!("{} {}", route.method.as_str(), route.path))
                            .collect::<Vec<_>>()
                            .join(", "),
                    )
                    .help("Capture names do not make routes distinct. Keep one handler or change the static path/method.")
                    .fingerprint(format!(
                        "AXD2003:{}:{}:{}:{}",
                        route.package,
                        route.router_id,
                        route.method.as_str(),
                        route.canonical_path
                    ))
                    .build(),
            )
        })
        .collect()
}

fn effective_router_context(
    index: &RouteIndex,
    route: &RouteInfo,
    referenced_router_ids: &BTreeSet<String>,
) -> String {
    index
        .routers
        .iter()
        .filter(|router| !referenced_router_ids.contains(&router.id))
        .find(|router| router.routes.iter().any(|node| node.route == *route))
        .map(|router| router.id.clone())
        .unwrap_or_else(|| route.router_id.clone())
}

pub(super) fn check_missing_health(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter(|_| !context.project.route_index.has_path(&context.config.detect.health_paths))
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("No health endpoint was detected.")
                .evidence("route_index", "missing /health or configured health path")
                .help("Add a cheap liveness endpoint such as `/health` or configure detect.health_paths.")
                .fingerprint(format!("AXD2006:{}:missing-health", package.name))
                .build()
        })
        .collect()
}

pub(super) fn check_missing_readiness(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    if !context.config.profile.is_production_like()
        && context.config.project.runtime != RuntimeKind::Container
    {
        return Vec::new();
    }
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter(|_| {
            !context
                .project
                .route_index
                .has_path(&context.config.detect.readiness_paths)
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("No readiness endpoint was detected.")
                .evidence("route_index", "missing /ready or configured readiness path")
                .help("Add a readiness endpoint that checks dependencies needed to serve traffic.")
                .fingerprint(format!("AXD2007:{}:missing-readiness", package.name))
                .build()
        })
        .collect()
}

pub(super) fn check_legacy_route_syntax(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .route_index
        .routes
        .iter()
        .filter(|route| route.path.contains("/:") || route.path.contains("/*"))
        .filter(|route| {
            package(context.project, &route.package)
                .and_then(|package| package.axum_version.as_ref())
                .map(|version| version >= &Version::new(0, 8, 0))
                .unwrap_or(false)
        })
        .filter(|route| !source_contains(context, &route.package, ".without_v07_checks()"))
        .map(|route| {
            base(metadata)
                .package(route.package.clone())
                .span(route.span.clone())
                .message(format!(
                    "Route `{}` uses Axum 0.7 capture syntax while the package depends on Axum >= 0.8.",
                    route.path
                ))
                .evidence("route", route.path.clone())
                .help("Use `{id}` and `{*path}` capture syntax or call `.without_v07_checks()` intentionally.")
                .fingerprint(format!(
                    "AXD2009:{}:{}:{}",
                    route.package,
                    route.method.as_str(),
                    route.path
                ))
                .build()
        })
        .collect()
}

pub(super) fn check_layer_before_later_routes(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut seen = BTreeSet::new();
    for package in selected_axum_packages(context.project) {
        for layer in context
            .project
            .route_index
            .package_router_layers(&package.name)
        {
            if layer.routes_after > 0
                && seen.insert((
                    package.name.clone(),
                    layer.span.file.clone(),
                    layer.span.line,
                    "router",
                ))
            {
                diagnostics.push(
                    base(metadata)
                        .package(package.name.clone())
                        .span(layer.span.clone())
                        .message(
                            "A layer is applied before a later route is added in the same chain.",
                        )
                        .evidence("layer", layer.layer.clone())
                        .help("Axum applies Router::layer/route_layer to routes that already exist. Move shared layers after all routes if the later route should receive them.")
                        .fingerprint(format!(
                            "AXD2010:{}:{}:{}",
                            package.name, layer.span.file, layer.span.line
                        ))
                        .build(),
                );
            }
        }

        for layer in context
            .project
            .route_index
            .package_route_layers(&package.name)
        {
            if layer.routes_after > 0
                && seen.insert((
                    package.name.clone(),
                    layer.span.file.clone(),
                    layer.span.line,
                    "route",
                ))
            {
                diagnostics.push(
                    base(metadata)
                        .package(package.name.clone())
                        .span(layer.span.clone())
                        .message(
                            "A layer is applied before a later route is added in the same chain.",
                        )
                        .evidence("layer", layer.layer.clone())
                        .help("Axum applies Router::layer/route_layer to routes that already exist. Move shared layers after all routes if the later route should receive them.")
                        .fingerprint(format!(
                            "AXD2010:{}:{}:{}",
                            package.name, layer.span.file, layer.span.line
                        ))
                        .build(),
                );
            }
        }
    }
    diagnostics
}

pub(super) fn check_route_layer_empty(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut seen = BTreeSet::new();
    for package in selected_axum_packages(context.project) {
        for layer in context
            .project
            .route_index
            .package_route_layers(&package.name)
        {
            if layer.routes_before == 0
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
                        .message("route_layer appears before any route in this file.")
                        .evidence("route_layer", layer.layer.clone())
                        .help("Add routes before route_layer, or use Router::layer if you intend to wrap fallback behavior.")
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

pub(super) fn check_mutating_route_without_auth(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .route_index
        .routes
        .iter()
        .filter(|route| route.method.is_mutating())
        .filter(|route| {
            !context
                .config
                .detect
                .public_paths
                .iter()
                .any(|path| path_matches_public(&route.path, path))
        })
        .filter(|route| route.auth_markers.is_empty())
        .filter(|route| !handler_has_auth_marker(context, route))
        .map(|route| {
            base(metadata)
                .package(route.package.clone())
                .span(route.span.clone())
                .message(format!(
                    "{} {} has no visible auth extractor or auth middleware marker.",
                    route.method.as_str(),
                    route.path
                ))
                .evidence("route", format!("{} {}", route.method.as_str(), route.path))
                .help("Add an auth extractor/layer or configure detect.auth_extractors/auth_middleware for your project.")
                .fingerprint(format!(
                    "AXD9001:{}:{}:{}",
                    route.package,
                    route.method.as_str(),
                    route.canonical_path
                ))
                .build()
        })
        .collect()
}
