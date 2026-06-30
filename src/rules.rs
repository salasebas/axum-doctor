use semver::Version;
use std::collections::{BTreeMap, BTreeSet};

use crate::config::RuntimeKind;
use crate::model::{
    Confidence, Diagnostic, FunctionInfo, HttpMethod, PackageInfo, ProjectSnapshot, RouteInfo,
    SourceFile, SourceSpan,
};
use crate::rule::{RuleContext, RuleMetadata};

mod deployment;
mod project;
mod registry;

use deployment::{check_docker_debug_build, check_docker_latest};
use project::{
    check_missing_lockfile, check_multiple_axum_apps, check_no_axum,
    check_suppression_missing_reason, check_unused_suppression_metadata, check_workspace_resolver,
};
pub use registry::{built_in_rules, dev_rule_overrides};

fn check_missing_tokio_runtime(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| package.has_binary_target())
        .filter(|package| {
            source_contains(context, &package.name, "axum::serve")
                && !source_contains_any(context, &package.name, &["#[tokio::main]", "tokio::runtime"])
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("The package calls axum::serve, but no Tokio runtime marker was found.")
                .evidence("source", "axum::serve without #[tokio::main] or tokio::runtime")
                .help("Initialize a Tokio runtime, usually with `#[tokio::main]` on the binary entry point.")
                .fingerprint(format!("AXD1001:{}:missing-tokio-runtime", package.name))
                .build()
        })
        .collect()
}

fn check_missing_graceful_shutdown(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    find_lines(context, |line| line.contains("axum::serve"))
        .into_iter()
        .filter(|(file, _, _)| !file.text.contains("with_graceful_shutdown"))
        .map(|(file, line, text)| {
            base(metadata)
                .package(file.package.clone())
                .span(file.span_at(line, 1))
                .message("axum::serve is used without `.with_graceful_shutdown(...)`.")
                .evidence("source_call", text.trim())
                .help("Add a shutdown future that handles Ctrl+C and SIGTERM before awaiting the server.")
                .fingerprint(format!("AXD1003:{}:{}:serve", file.package, file.relative_path))
                .build()
        })
        .collect()
}

fn check_hardcoded_bind(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    find_lines(context, |line| {
        line.contains("TcpListener::bind(\"0.0.0.0:")
            || line.contains("TcpListener::bind(\"127.0.0.1:")
            || line.contains("SocketAddr::from(([0, 0, 0, 0],")
            || line.contains("SocketAddr::from(([127, 0, 0, 1],")
    })
    .into_iter()
    .map(|(file, line, text)| {
        base(metadata)
            .package(file.package.clone())
            .span(file.span_at(line, 1))
            .message("The server bind address or port appears to be hardcoded.")
            .evidence("source", text.trim())
            .help("Load bind host/port from typed configuration or environment at startup.")
            .fingerprint(format!(
                "AXD1004:{}:{}:{line}",
                file.package, file.relative_path
            ))
            .build()
    })
    .collect()
}

fn check_missing_fallback(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_duplicate_routes(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    let mut groups: BTreeMap<(String, HttpMethod, String), Vec<&RouteInfo>> = BTreeMap::new();
    for route in &context.project.route_index.routes {
        groups
            .entry((
                route.package.clone(),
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
                        "AXD2003:{}:{}:{}",
                        route.package,
                        route.method.as_str(),
                        route.canonical_path
                    ))
                    .build(),
            )
        })
        .collect()
}

fn check_missing_health(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_missing_readiness(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_legacy_route_syntax(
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

fn check_layer_before_later_routes(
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

fn check_route_layer_empty(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_missing_trace_layer(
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

fn check_missing_request_id(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_missing_timeout(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_missing_body_limit(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_permissive_cors(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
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

fn check_cors_credentials_wildcard(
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
                .span(first_pattern_span(file, "allow_credentials(true)"))
                .message("CORS credentials are enabled with a wildcard/permissive origin policy.")
                .evidence("source", "allow_credentials(true) with wildcard origin")
                .help("Browsers reject many wildcard+credentials combinations; configure exact origins when credentials are needed.")
                .fingerprint(format!("AXD3006:{}:{}:cors-credentials", file.package, file.relative_path))
                .build()
        })
        .collect()
}

fn check_missing_tracing_subscriber(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter(|package| {
            !source_contains_any(
                context,
                &package.name,
                &[
                    "tracing_subscriber::fmt::init",
                    "tracing_subscriber::registry",
                    ".with_env_filter",
                    ".init()",
                ],
            )
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("No tracing subscriber initialization was detected.")
                .evidence("source", "missing tracing_subscriber init")
                .help("Initialize tracing_subscriber in the binary before serving requests.")
                .fingerprint(format!(
                    "AXD4001:{}:missing-tracing-subscriber",
                    package.name
                ))
                .build()
        })
        .collect()
}

fn check_debug_prints(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    find_lines(context, |line| {
        line.contains("println!(") || line.contains("eprintln!(") || line.contains("dbg!(")
    })
    .into_iter()
    .filter(|(file, _, _)| !file.relative_path.as_str().contains("/tests/"))
    .map(|(file, line, text)| {
        base(metadata)
            .package(file.package.clone())
            .span(file.span_at(line, 1))
            .message("Debug-style printing was found in application source.")
            .evidence("source", text.trim())
            .help("Use tracing macros so logs carry structured fields and respect runtime filters.")
            .fingerprint(format!(
                "AXD4003:{}:{}:{line}",
                file.package, file.relative_path
            ))
            .build()
    })
    .collect()
}

fn check_pool_inside_handler(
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

fn check_reqwest_client_inside_handler(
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

fn check_reqwest_client_without_timeout(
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

fn check_env_inside_handler(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    handler_body_diagnostics(
        context,
        metadata,
        &["std::env::var", "env::var("],
        "An environment variable is read inside an Axum handler.",
        "Load configuration at startup and store typed config in AppState.",
        "AXD7002",
        "env-var-in-handler",
    )
}

fn check_hardcoded_secret(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    find_lines(context, looks_like_secret_line)
        .into_iter()
        .map(|(file, line, text)| {
            let mut diagnostic = base(metadata)
                .package(file.package.clone())
                .span(file.span_at(line, 1))
                .message("A hardcoded secret-like value was detected.")
                .evidence(
                    "rule",
                    format!("{} hardcoded secret-like value", metadata.id),
                );

            if let Some(identifier) = safe_secret_identifier(text) {
                diagnostic = diagnostic.evidence("identifier", identifier);
            }

            diagnostic
                .evidence("value_class", "credential-shaped string")
                .help(
                    "Move secrets to environment/configuration and avoid committing secret values.",
                )
                .fingerprint(format!(
                    "AXD7003:{}:{}:{line}",
                    file.package, file.relative_path
                ))
                .build()
        })
        .collect()
}

fn check_unwrap_inside_handler(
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

fn check_todo_inside_handler(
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

fn check_panic_inside_handler(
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

fn check_mutating_route_without_auth(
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

fn check_duplicate_runtime_crates(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let core_crates = [
        "axum",
        "tower",
        "tower-http",
        "tokio",
        "hyper",
        "http",
        "http-body",
        "bytes",
        "tracing",
        "serde",
        "sqlx",
        "reqwest",
    ];
    core_crates
        .iter()
        .filter_map(|crate_name| {
            let versions = context.project.dependencies.versions_for(crate_name)?;
            let majors = versions
                .iter()
                .filter_map(|version| Version::parse(version).ok().map(|version| version.major))
                .collect::<std::collections::BTreeSet<_>>();
            (majors.len() > 1).then(|| {
                base(metadata)
                    .message(format!(
                        "Multiple major versions of `{crate_name}` were found: {}.",
                        versions.iter().cloned().collect::<Vec<_>>().join(", ")
                    ))
                    .evidence("cargo_metadata", format!("{crate_name}: {versions:?}"))
                    .help("Review duplicate core runtime crates. cargo-deny can enforce broader dependency policy.")
                    .fingerprint(format!("AXD12001:{crate_name}:multiple-majors"))
                    .build()
            })
        })
        .collect()
}

fn base(metadata: &RuleMetadata) -> crate::model::DiagnosticBuilder {
    metadata.diagnostic_builder()
}

fn selected_axum_packages(project: &ProjectSnapshot) -> impl Iterator<Item = &PackageInfo> {
    project
        .workspace
        .selected()
        .filter(|package| package.depends_on_axum)
}

fn package<'a>(project: &'a ProjectSnapshot, name: &str) -> Option<&'a PackageInfo> {
    project
        .workspace
        .packages
        .iter()
        .find(|package| package.name == name)
}

fn route_count(context: &RuleContext<'_>, package: &str) -> usize {
    context.project.route_index.package_routes(package).count()
}

fn source_contains(context: &RuleContext<'_>, package: &str, needle: &str) -> bool {
    context
        .project
        .source_index
        .package_files(package)
        .any(|file| file.text.contains(needle))
}

fn source_contains_any(context: &RuleContext<'_>, package: &str, needles: &[&str]) -> bool {
    context.project.source_index.contains_any(package, needles)
}

fn missing_package_pattern(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
    accepted: &[&str],
    message: &'static str,
    help: &'static str,
    id: &'static str,
    slug: &'static str,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter(|package| !source_contains_any(context, &package.name, accepted))
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message(message)
                .evidence(
                    "source_index",
                    format!("missing patterns: {}", accepted.join(", ")),
                )
                .help(help)
                .fingerprint(format!("{id}:{}:{slug}", package.name))
                .build()
        })
        .collect()
}

fn find_lines<'a>(
    context: &RuleContext<'a>,
    predicate: fn(&str) -> bool,
) -> Vec<(&'a SourceFile, usize, &'a str)> {
    let mut matches = Vec::new();
    for file in &context.project.source_index.files {
        for (index, line) in file.text.lines().enumerate() {
            if predicate(line) {
                matches.push((file, index + 1, line));
            }
        }
    }
    matches
}

fn handler_body_diagnostics(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
    needles: &[&str],
    message: &'static str,
    help: &'static str,
    id: &'static str,
    slug: &'static str,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for file in &context.project.source_index.files {
        for function in file.functions.iter().filter(|function| function.is_handler) {
            if let Some(needle) = needles
                .iter()
                .find(|needle| function.body.contains(**needle))
            {
                diagnostics.push(
                    base(metadata)
                        .package(file.package.clone())
                        .span(file.span_at(function.start_line, 1))
                        .message(message)
                        .evidence("handler", format!("{} contains `{needle}`", function.name))
                        .help(help)
                        .fingerprint(format!(
                            "{id}:{}:{}:{}:{slug}",
                            file.package, file.relative_path, function.name
                        ))
                        .build(),
                );
            }
        }
    }
    diagnostics
}

fn looks_like_secret_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let name_like = ["secret", "password", "api_key", "apikey", "token"]
        .iter()
        .any(|needle| lower.contains(needle));
    let value_like = line.contains('"')
        || line.contains("sk_live_")
        || line.contains("sk_test_")
        || line.contains("ghp_")
        || line.contains("gho_")
        || line.contains("AKIA");
    name_like && value_like && !lower.contains("example") && !lower.contains("placeholder")
}

fn safe_secret_identifier(line: &str) -> Option<String> {
    let assignment_left = line.split_once('=').map_or(line, |(left, _)| left);
    assignment_left
        .split(|character: char| !is_rust_identifier_character(character))
        .rfind(|candidate| {
            !candidate.is_empty()
                && is_safe_identifier(candidate)
                && secret_name_candidate(candidate)
        })
        .map(ToString::to_string)
}

fn is_rust_identifier_character(character: char) -> bool {
    character == '_' || character.is_ascii_alphanumeric()
}

fn is_safe_identifier(candidate: &str) -> bool {
    candidate
        .chars()
        .next()
        .is_some_and(|character| character == '_' || character.is_ascii_alphabetic())
        && candidate.chars().all(is_rust_identifier_character)
}

fn secret_name_candidate(candidate: &str) -> bool {
    let lower = candidate.to_ascii_lowercase();
    ["secret", "password", "api_key", "apikey", "token"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn first_pattern_span(file: &SourceFile, pattern: &str) -> SourceSpan {
    for (index, line) in file.text.lines().enumerate() {
        if let Some(column) = line.find(pattern) {
            return file.span_at(index + 1, column + 1);
        }
    }
    file.span_at(1, 1)
}

fn handler_has_auth_marker(context: &RuleContext<'_>, route: &RouteInfo) -> bool {
    if route.handler_name.is_none() && route.handler_qualified_path.is_none() {
        return false;
    }
    context
        .project
        .source_index
        .package_files(&route.package)
        .flat_map(|file| &file.functions)
        .filter(|function| route_matches_function(route, function))
        .any(|function| {
            context
                .config
                .detect
                .auth_extractors
                .iter()
                .any(|marker| function.signature.contains(marker) || function.body.contains(marker))
        })
}

fn route_matches_function(route: &RouteInfo, function: &FunctionInfo) -> bool {
    if let Some(handler_qualified_path) = &route.handler_qualified_path {
        if route.confidence == Confidence::Low && !handler_qualified_path.contains("::") {
            return false;
        }
        return handler_qualified_path == &function_qualified_path(function);
    }

    route
        .handler_name
        .as_ref()
        .is_some_and(|handler_name| function.name == *handler_name)
}

fn function_qualified_path(function: &FunctionInfo) -> String {
    let mut path = function.module_path.clone();
    path.push(function.name.clone());
    path.join("::")
}

fn path_matches_public(path: &str, public_path: &str) -> bool {
    if let Some(prefix) = public_path.strip_suffix('*') {
        path.starts_with(prefix)
    } else {
        path == public_path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_rule_metadata_is_complete() {
        let registry = built_in_rules();
        let mut ids = BTreeSet::new();

        for rule in registry.rules() {
            let metadata = &rule.metadata;
            assert!(ids.insert(metadata.id), "duplicate rule id {}", metadata.id);
            assert!(metadata.id.starts_with("AXD"), "invalid id {}", metadata.id);
            assert!(
                !metadata.title.trim().is_empty(),
                "{} missing title",
                metadata.id
            );
            assert!(
                !metadata.explanation.trim().is_empty(),
                "{} missing explanation",
                metadata.id
            );
            assert!(
                !metadata.remediation.trim().is_empty(),
                "{} missing remediation",
                metadata.id
            );
            assert!(
                !metadata.execution_mode.as_str().is_empty(),
                "{} missing execution mode",
                metadata.id
            );
            assert!(!metadata.tags.is_empty(), "{} missing tags", metadata.id);

            if let Some(path) = metadata.required_docs_path() {
                assert!(
                    std::path::Path::new(&path).exists(),
                    "{} docs path `{}` does not exist",
                    metadata.id,
                    path
                );
                let docs_url = metadata.docs_url().unwrap_or_default();
                assert!(!docs_url.is_empty(), "{} missing docs URL", metadata.id);
                assert!(
                    docs_url.starts_with("https://github.com/salasebas/axum-doctor/blob/main/"),
                    "{} docs URL is not repository-local: {}",
                    metadata.id,
                    docs_url
                );
                assert!(
                    docs_url.ends_with(&path),
                    "{} docs URL `{}` does not point at `{}`",
                    metadata.id,
                    docs_url,
                    path
                );
            } else {
                assert!(
                    metadata.docs_url().is_some() || metadata.docs_missing_reason().is_some(),
                    "{} must have docs or an explicit missing-docs reason",
                    metadata.id
                );
            }
        }
    }

    #[test]
    fn source_scanning_rules_declare_source_modes() {
        let raw_source_rule_ids = BTreeSet::from([
            "AXD1001", "AXD1003", "AXD1004", "AXD3001", "AXD3002", "AXD3003", "AXD3004", "AXD3005",
            "AXD3006", "AXD4001", "AXD4003", "AXD5002", "AXD6001", "AXD6002", "AXD7002", "AXD7003",
            "AXD8002", "AXD8003", "AXD8004", "AXD9001",
        ]);

        for rule in built_in_rules().rules() {
            if raw_source_rule_ids.contains(rule.metadata.id) {
                assert!(
                    rule.metadata.execution_mode.permits_raw_source_scan(),
                    "{} scans source text but declares {}",
                    rule.metadata.id,
                    rule.metadata.execution_mode.as_str()
                );
            }
        }
    }
}
