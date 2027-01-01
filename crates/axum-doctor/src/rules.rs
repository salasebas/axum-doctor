mod config;
mod cors;
mod deployment;
mod handlers;
mod helpers;
mod inbound;
mod middleware;
mod observability;
mod project;
mod registry;
mod routing;
mod runtime;

use crate::model::ProjectSnapshot;

pub(crate) use handlers::PANIC_IN_HANDLER;
pub(crate) use project::UNPARSED_SOURCE;
pub use registry::built_in_rules;

pub(crate) fn retired_rule(id: &str) -> Option<&'static str> {
    match id {
        "AXD0002" => Some(include_str!("../docs/rules/AXD0002.md")),
        "AXD0005" => Some(include_str!("../docs/rules/AXD0005.md")),
        "AXD1001" => Some(include_str!("../docs/rules/AXD1001.md")),
        "AXD1004" => Some(include_str!("../docs/rules/AXD1004.md")),
        "AXD4001" => Some(include_str!("../docs/rules/AXD4001.md")),
        "AXD11002" => Some(include_str!("../docs/rules/AXD11002.md")),
        "AXD12001" => Some(include_str!("../docs/rules/AXD12001.md")),
        _ => None,
    }
}

pub(crate) struct RuleProject {
    pub(crate) snapshot: ProjectSnapshot,
    services: std::cell::OnceCell<Vec<inbound::Service>>,
}

impl RuleProject {
    pub(crate) fn new(snapshot: ProjectSnapshot) -> Self {
        Self {
            snapshot,
            services: std::cell::OnceCell::new(),
        }
    }

    fn services(&self) -> &[inbound::Service] {
        self.services
            .get_or_init(|| inbound::inbound_services(&self.snapshot))
    }
}

impl std::ops::Deref for RuleProject {
    type Target = ProjectSnapshot;

    fn deref(&self) -> &Self::Target {
        &self.snapshot
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use crate::model::{Category, Confidence, Severity};
    use crate::rule::RuleExecutionMode;

    use super::built_in_rules;

    #[derive(Debug, Clone, Copy)]
    struct ExpectedRule {
        id: &'static str,
        title: &'static str,
        category: Category,
        severity: Severity,
        confidence: Confidence,
        mode: RuleExecutionMode,
        tags: &'static [&'static str],
        docs_url_present: bool,
        explanation: &'static str,
        remediation: &'static str,
    }

    #[test]
    fn built_in_rule_catalog_matches_characterized_metadata() {
        let registry = built_in_rules();
        let expected = expected_rule_catalog();

        assert_eq!(
            registry.rules().len(),
            expected.len(),
            "characterization table must cover every built-in catalog entry"
        );

        for (actual, expected) in registry.rules().iter().zip(expected) {
            assert_eq!(actual.id, expected.id);
            assert_eq!(actual.title, expected.title, "{}", expected.id);
            assert_eq!(actual.category, expected.category, "{}", expected.id);
            assert_eq!(
                actual.default_severity, expected.severity,
                "{}",
                expected.id
            );
            assert_eq!(
                actual.default_confidence, expected.confidence,
                "{}",
                expected.id
            );
            assert_eq!(actual.execution_mode, expected.mode, "{}", expected.id);
            assert_eq!(actual.tags, expected.tags, "{}", expected.id);
            assert_eq!(
                actual.docs_url().is_some(),
                expected.docs_url_present,
                "{}",
                expected.id
            );
            assert_eq!(actual.explanation, expected.explanation, "{}", expected.id);
            assert_eq!(actual.remediation, expected.remediation, "{}", expected.id);
        }
    }

    #[test]
    fn built_in_rule_metadata_is_complete() {
        let registry = built_in_rules();
        let mut ids = BTreeSet::new();

        for metadata in registry.rules() {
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
                    docs_url.starts_with(
                        "https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/"
                    ),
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
    fn built_in_rule_modes_match_expected_ids() {
        let expected_modes = BTreeMap::from([
            ("AXD0001", RuleExecutionMode::Workspace),
            ("AXD0003", RuleExecutionMode::Workspace),
            ("AXD0006", RuleExecutionMode::Workspace),
            ("AXD0007", RuleExecutionMode::DiagnosticPipeline),
            ("AXD0008", RuleExecutionMode::SourceFileScan),
            ("AXD1003", RuleExecutionMode::SourceFileScan),
            ("AXD2001", RuleExecutionMode::RouteIndex),
            ("AXD2003", RuleExecutionMode::RouteIndex),
            ("AXD2006", RuleExecutionMode::RouteIndex),
            ("AXD2007", RuleExecutionMode::RouteIndex),
            ("AXD2009", RuleExecutionMode::RouteIndex),
            ("AXD2010", RuleExecutionMode::RouteTree),
            ("AXD2011", RuleExecutionMode::RouteTree),
            ("AXD3001", RuleExecutionMode::SourceFileScan),
            ("AXD3002", RuleExecutionMode::SourceFileScan),
            ("AXD3003", RuleExecutionMode::SourceFileScan),
            ("AXD3004", RuleExecutionMode::SourceFileScan),
            ("AXD3005", RuleExecutionMode::SourceFileScan),
            ("AXD3006", RuleExecutionMode::SourceFileScan),
            ("AXD4003", RuleExecutionMode::SourceFileScan),
            ("AXD4004", RuleExecutionMode::SourceFileScan),
            ("AXD5002", RuleExecutionMode::HandlerBody),
            ("AXD6001", RuleExecutionMode::HandlerBody),
            ("AXD6002", RuleExecutionMode::SourceFileScan),
            ("AXD7002", RuleExecutionMode::HandlerBody),
            ("AXD7003", RuleExecutionMode::SourceFileScan),
            ("AXD8002", RuleExecutionMode::HandlerBody),
            ("AXD8003", RuleExecutionMode::HandlerBody),
            ("AXD8004", RuleExecutionMode::HandlerBody),
            ("AXD9001", RuleExecutionMode::HandlerBody),
            ("AXD11003", RuleExecutionMode::WorkspaceFileScan),
        ]);
        let registry = built_in_rules();

        assert_eq!(
            registry.rules().len(),
            expected_modes.len(),
            "mode expectations must cover every built-in catalog entry"
        );
        for metadata in registry.rules() {
            assert_eq!(
                expected_modes.get(metadata.id),
                Some(&metadata.execution_mode),
                "{} must declare its expected execution mode",
                metadata.id
            );
        }
    }

    #[test]
    fn executable_rules_match_the_catalog_in_order() {
        let registry = built_in_rules();
        let expected = registry
            .rules()
            .iter()
            .filter(|rule| rule.execution_mode != RuleExecutionMode::DiagnosticPipeline)
            .collect::<Vec<_>>();
        let actual = registry
            .executable_rules()
            .iter()
            .map(|rule| &rule.metadata)
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }

    #[test]
    fn pipeline_diagnostics_are_catalog_only() {
        let registry = built_in_rules();

        assert!(
            registry.rules().iter().any(|rule| rule.id == "AXD0007"
                && rule.execution_mode == RuleExecutionMode::DiagnosticPipeline),
            "AXD0007 must remain visible in the rule catalog"
        );
        assert!(
            registry
                .executable_rules()
                .iter()
                .all(|rule| rule.metadata.id != "AXD0007"),
            "AXD0007 must not be represented as a no-op executable rule"
        );
    }

    fn expected_rule_catalog() -> &'static [ExpectedRule] {
        &[
            ExpectedRule {
                id: "AXD0001",
                title: "No Axum app detected",
                category: Category::Project,
                severity: Severity::Info,
                confidence: Confidence::High,
                mode: RuleExecutionMode::Workspace,
                tags: &["project"],
                docs_url_present: true,
                explanation: "No workspace member depends directly on `axum`.",
                remediation: "Check the workspace path and the app's `[dependencies]` section in `Cargo.toml`.",
            },
            ExpectedRule {
                id: "AXD0003",
                title: "No Cargo.lock for application package",
                category: Category::Project,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::Workspace,
                tags: &["project", "ci"],
                docs_url_present: true,
                explanation: "Reports binary packages whose workspace lacks Cargo.lock.",
                remediation: "Commit Cargo.lock to pin dependency versions across builds.",
            },
            ExpectedRule {
                id: "AXD0006",
                title: "Suppression missing reason",
                category: Category::Project,
                severity: Severity::Info,
                confidence: Confidence::High,
                mode: RuleExecutionMode::Workspace,
                tags: &["project", "suppressions"],
                docs_url_present: true,
                explanation: "Reports inline suppressions missing a required reason.",
                remediation: "Add reason=\"...\" to each suppression you keep.",
            },
            ExpectedRule {
                id: "AXD0008",
                title: "Unparsed source file",
                category: Category::Project,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["project", "syntax"],
                docs_url_present: true,
                explanation: "Reports files that syntax checks skipped after a parse error.",
                remediation: "Fix the syntax error. For valid Rust, exclude the file or lower this rule's severity.",
            },
            ExpectedRule {
                id: "AXD0007",
                title: "Unused suppression",
                category: Category::Project,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::DiagnosticPipeline,
                tags: &["project", "suppressions"],
                docs_url_present: true,
                explanation: "Reports inline suppressions that matched no findings in this run.",
                remediation: "Remove stale suppressions or correct the rule ID or scope.",
            },
            ExpectedRule {
                id: "AXD1003",
                title: "Missing graceful shutdown",
                category: Category::Runtime,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["runtime", "shutdown"],
                docs_url_present: true,
                explanation: "Without graceful shutdown, stopping the server can interrupt requests in progress.",
                remediation: "Pass a shutdown future to `.with_graceful_shutdown(...)` before awaiting `axum::serve`.",
            },
            ExpectedRule {
                id: "AXD2001",
                title: "Missing fallback handler",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router"],
                docs_url_present: true,
                explanation: "The package defines routes but has no explicit fallback for unmatched paths.",
                remediation: "Use `Router::fallback` to return a consistent 404 response.",
            },
            ExpectedRule {
                id: "AXD2003",
                title: "Duplicate route",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router"],
                docs_url_present: true,
                explanation: "The same router registers an HTTP method and path more than once. Capture names do not distinguish routes.",
                remediation: "Use one path spelling with distinct methods, or change a literal path segment.",
            },
            ExpectedRule {
                id: "AXD2006",
                title: "Missing health endpoint",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router", "deployment"],
                docs_url_present: true,
                explanation: "No route matches a health check path in `detect.health_paths`.",
                remediation: "Add a liveness endpoint such as `/health` or list the existing path in `detect.health_paths`.",
            },
            ExpectedRule {
                id: "AXD2007",
                title: "Missing readiness endpoint",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router", "deployment"],
                docs_url_present: true,
                explanation: "No route matches a configured readiness path in a container or production-like profile.",
                remediation: "Add a readiness endpoint such as `/ready` or list the existing path in `detect.readiness_paths`.",
            },
            ExpectedRule {
                id: "AXD2009",
                title: "Legacy path capture syntax under Axum >= 0.8",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router", "axum-0.8"],
                docs_url_present: true,
                explanation: "Axum 0.8 and later require braces around path captures.",
                remediation: "Replace `:id` with `{id}` and `*path` with `{*path}`.",
            },
            ExpectedRule {
                id: "AXD2010",
                title: "Layer applied before later routes",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::RouteTree,
                tags: &["router", "middleware"],
                docs_url_present: true,
                explanation: "`Router::layer` and `Router::route_layer` apply only to routes already registered.",
                remediation: "Move the layer after the last route it should wrap.",
            },
            ExpectedRule {
                id: "AXD2011",
                title: "route_layer called on empty router",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::RouteTree,
                tags: &["router", "middleware"],
                docs_url_present: true,
                explanation: "`Router::route_layer` panics when the router has no routes.",
                remediation: "Register the routes before calling `route_layer`.",
            },
            ExpectedRule {
                id: "AXD3001",
                title: "Missing TraceLayer",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "observability"],
                docs_url_present: true,
                explanation: "The package defines routes but has no visible reference to `TraceLayer` or `tower_http::trace`.",
                remediation: "Add `tower_http::trace::TraceLayer::new_for_http()` to the router.",
            },
            ExpectedRule {
                id: "AXD3002",
                title: "Missing request ID middleware",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "observability"],
                docs_url_present: true,
                explanation: "The package defines routes but has no recognized request ID middleware.",
                remediation: "Set and propagate request IDs, or disable this rule if an upstream service handles them.",
            },
            ExpectedRule {
                id: "AXD3003",
                title: "Missing request timeout",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "timeout"],
                docs_url_present: true,
                explanation: "A served or exported route reads the request body or awaits work without a confirmed request timeout.",
                remediation: "Apply `tower_http::timeout::TimeoutLayer` after registering the last route it should cover.",
            },
            ExpectedRule {
                id: "AXD3004",
                title: "Missing request body limit",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "security"],
                docs_url_present: true,
                explanation: "A route disables Axum's default body limit without a replacement, or the analyzer cannot verify the limit.",
                remediation: "Keep the default limit, set `DefaultBodyLimit::max(bytes)`, or apply `RequestBodyLimitLayer`.",
            },
            ExpectedRule {
                id: "AXD3005",
                title: "Permissive CORS in production",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "security", "cors"],
                docs_url_present: true,
                explanation: "A CORS policy allows all origins, methods, or headers in a production-like profile.",
                remediation: "Allow only the origins, methods, and headers your browser clients need.",
            },
            ExpectedRule {
                id: "AXD3006",
                title: "CORS credentials with wildcard origin",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "security", "cors"],
                docs_url_present: true,
                explanation: "Browsers reject credentialed CORS responses with a wildcard origin.",
                remediation: "Start with `CorsLayer::new()` and explicit allowlists, or disable credentials.",
            },
            ExpectedRule {
                id: "AXD4003",
                title: "println/eprintln in server code",
                category: Category::Observability,
                severity: Severity::Info,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["observability"],
                docs_url_present: true,
                explanation: "Reports println! or eprintln! calls in handlers and at server startup or shutdown.",
                remediation: "Replace the print with a structured tracing event.",
            },
            ExpectedRule {
                id: "AXD4004",
                title: "dbg! in production code",
                category: Category::Observability,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["observability"],
                docs_url_present: true,
                explanation: "Reports dbg! calls outside test code. The macro also prints in release builds.",
                remediation: "Remove the dbg! call or replace it with a structured tracing event.",
            },
            ExpectedRule {
                id: "AXD5002",
                title: "Pool created inside handler",
                category: Category::Database,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["database", "sqlx"],
                docs_url_present: true,
                explanation: "Reports database pool construction inside route handlers.",
                remediation: "Create the pool at startup and share it across handlers.",
            },
            ExpectedRule {
                id: "AXD6001",
                title: "reqwest Client created inside handler",
                category: Category::HttpClient,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["http-client", "reqwest"],
                docs_url_present: true,
                explanation: "Reports reqwest Client construction inside route handlers.",
                remediation: "Create the reqwest client at startup and share it across handlers.",
            },
            ExpectedRule {
                id: "AXD6002",
                title: "reqwest client without timeout",
                category: Category::HttpClient,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["http-client", "reqwest"],
                docs_url_present: true,
                explanation: "Reports async reqwest clients built without a visible total timeout. Requests may set their own deadlines.",
                remediation: "Set ClientBuilder::timeout or use RequestBuilder::timeout on each request.",
            },
            ExpectedRule {
                id: "AXD7002",
                title: "Environment variable read inside handler",
                category: Category::Config,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["config"],
                docs_url_present: true,
                explanation: "Reports environment variable reads inside route handlers.",
                remediation: "Read the environment at startup and pass typed settings to handlers.",
            },
            ExpectedRule {
                id: "AXD7003",
                title: "Hardcoded secret-like value",
                category: Category::Config,
                severity: Severity::Error,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["config", "security", "secrets"],
                docs_url_present: true,
                explanation: "Reports possible hardcoded secrets without showing their values.",
                remediation: "Use environment variables, a secret manager, or untracked local settings.",
            },
            ExpectedRule {
                id: "AXD8002",
                title: "unwrap/expect in handler",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["errors"],
                docs_url_present: true,
                explanation: "Reports unwrap or expect calls inside route handlers.",
                remediation: "Handle the failure or return a structured error.",
            },
            ExpectedRule {
                id: "AXD8003",
                title: "todo/unimplemented in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["errors"],
                docs_url_present: true,
                explanation: "Reports todo or unimplemented macros inside route handlers.",
                remediation: "Implement the handler before exposing the route.",
            },
            ExpectedRule {
                id: "AXD8004",
                title: "panic in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["errors"],
                docs_url_present: true,
                explanation: "Reports panic calls inside route handlers.",
                remediation: "Return a typed error or a fallback response.",
            },
            ExpectedRule {
                id: "AXD9001",
                title: "Mutating route without auth marker",
                category: Category::Security,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["security", "auth"],
                docs_url_present: true,
                explanation: "A mutating route outside `detect.public_paths` has no recognized authentication extractor or middleware.",
                remediation: "Add authentication. If this route already uses it, update `detect.auth_extractors` or `detect.auth_middleware`.",
            },
            ExpectedRule {
                id: "AXD11003",
                title: "Dockerfile runs debug build",
                category: Category::Deployment,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::WorkspaceFileScan,
                tags: &["deployment", "docker"],
                docs_url_present: true,
                explanation: "Reports Dockerfiles that build debug artifacts.",
                remediation: "Build production images with `cargo build --release`.",
            },
        ]
    }
}
