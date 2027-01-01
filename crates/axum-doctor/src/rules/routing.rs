use semver::Version;
use std::collections::{BTreeMap, BTreeSet};

use crate::config::RuntimeKind;
use crate::diagnostic_pipeline::route_anchor;
use crate::model::{Category, Confidence, Diagnostic, HttpMethod, RouteInfo, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{
    base, handler_body_rule, package, path_matches_public, route_count, route_index_rule,
    route_tree_rule, selected_axum_packages, source_contains, RuleSpec,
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
                explanation: "The package defines routes but has no explicit fallback for unmatched paths.",
                remediation: "Use `Router::fallback` to return a consistent 404 response.",
            },
            check_missing_fallback,
        ).opt_in(),
        route_index_rule(
            RuleSpec {
                id: "AXD2003",
                title: "Duplicate route",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["router"],
                explanation: "The same router registers an HTTP method and path more than once. Capture names do not distinguish routes.",
                remediation: "Use one path spelling with distinct methods, or change a literal path segment.",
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
                explanation: "No route matches a health check path in `detect.health_paths`.",
                remediation: "Add a liveness endpoint such as `/health` or list the existing path in `detect.health_paths`.",
            },
            check_missing_health,
        ).opt_in(),
        route_index_rule(
            RuleSpec {
                id: "AXD2007",
                title: "Missing readiness endpoint",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                tags: &["router", "deployment"],
                explanation: "No route matches a configured readiness path in a container or production-like profile.",
                remediation: "Add a readiness endpoint such as `/ready` or list the existing path in `detect.readiness_paths`.",
            },
            check_missing_readiness,
        ).opt_in(),
        route_index_rule(
            RuleSpec {
                id: "AXD2009",
                title: "Legacy path capture syntax under Axum >= 0.8",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["router", "axum-0.8"],
                explanation: "Axum 0.8 and later require braces around path captures.",
                remediation: "Replace `:id` with `{id}` and `*path` with `{*path}`.",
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
                explanation: "`Router::layer` and `Router::route_layer` apply only to routes already registered.",
                remediation: "Move the layer after the last route it should wrap.",
            },
            check_layer_before_later_routes,
        ).opt_in(),
        route_tree_rule(
            RuleSpec {
                id: "AXD2011",
                title: "route_layer called on empty router",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["router", "middleware"],
                explanation: "`Router::route_layer` panics when the router has no routes.",
                remediation: "Register the routes before calling `route_layer`.",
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
            explanation: "A mutating route outside `detect.public_paths` has no recognized authentication extractor or middleware.",
            remediation: "Add authentication. If this route already uses it, update `detect.auth_extractors` or `detect.auth_middleware`.",
        },
        check_mutating_route_without_auth,
    )
    .opt_in()]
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
                .message("This package defines routes without an explicit fallback.")
                .evidence("route_index", "routes without .fallback(...)")
                .help("Use `Router::fallback` to return a consistent 404 response for unmatched paths.")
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
    let mut groups: BTreeMap<(&str, HttpMethod, &str), Vec<&RouteInfo>> = BTreeMap::new();
    for root in context
        .project
        .route_index
        .routers
        .iter()
        .filter(|router| !referenced_router_ids.contains(&router.id))
    {
        for node in &root.routes {
            let route = &node.route;
            groups
                .entry((&root.id, route.method, &route.canonical_path))
                .or_default()
                .push(route);
        }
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
                        "This router registers `{} {}` {} times. Capture names do not distinguish routes.",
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
                    .help("Use one path spelling with distinct methods, or change a literal path segment.")
                    .fingerprint(route_anchor(route))
                    .build(),
            )
        })
        .collect()
}

pub(super) fn check_missing_health(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| {
            context.project.route_index.package_missing_endpoint(
                &package.name,
                &context.config.detect.health_paths,
            )
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("No route matches a configured health check path.")
                .evidence("route_index", "missing /health or configured health path")
                .help("Add a liveness endpoint such as `/health` or list the existing path in `detect.health_paths`.")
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
        .filter(|package| {
            context
                .project
                .route_index
                .package_missing_endpoint(&package.name, &context.config.detect.readiness_paths)
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("No route matches a configured readiness path.")
                .evidence("route_index", "missing /ready or configured readiness path")
                .help("Add a readiness endpoint such as `/ready` or list the existing path in `detect.readiness_paths`.")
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
                    "Route `{}` uses Axum 0.7 capture syntax with Axum 0.8 or later.",
                    route.path
                ))
                .evidence("route", route.path.clone())
                .help("Replace `:id` with `{id}` and `*path` with `{*path}`. Use `.without_v07_checks()` only for literal prefixes.")
                .fingerprint(route_anchor(route))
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
                        .message("This layer skips routes added later in the chain.")
                        .evidence("layer", layer.layer.clone())
                        .help("Move the layer after the last route it should wrap.")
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
                        .message("This layer skips routes added later in the chain.")
                        .evidence("layer", layer.layer.clone())
                        .help("Move the layer after the last route it should wrap.")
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
                        .help("Register the routes before calling `route_layer`.")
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
        .map(|route| {
            base(metadata)
                .package(route.package.clone())
                .span(route.span.clone())
                .message(format!(
                    "{} {} has no visible authentication extractor or middleware.",
                    route.method.as_str(),
                    route.path
                ))
                .evidence("route", format!("{} {}", route.method.as_str(), route.path))
                .help("Add authentication. If this route already uses it, update `detect.auth_extractors` or `detect.auth_middleware`.")
                .fingerprint(route_anchor(route))
                .build()
        })
        .collect()
}
