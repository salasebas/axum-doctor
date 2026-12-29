mod config;
mod dependencies;
mod deployment;
mod handlers;
mod helpers;
mod middleware;
mod observability;
mod production;
mod project;
mod registry;
mod request_timeout;
mod routing;
mod runtime;

pub(crate) use project::UNPARSED_SOURCE;
pub use registry::built_in_rules;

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
            ("AXD0002", RuleExecutionMode::Workspace),
            ("AXD0003", RuleExecutionMode::Workspace),
            ("AXD0005", RuleExecutionMode::Workspace),
            ("AXD0006", RuleExecutionMode::Workspace),
            ("AXD0007", RuleExecutionMode::DiagnosticPipeline),
            ("AXD0008", RuleExecutionMode::SourceFileScan),
            ("AXD1001", RuleExecutionMode::SourceFileScan),
            ("AXD1003", RuleExecutionMode::SourceFileScan),
            ("AXD1004", RuleExecutionMode::SourceFileScan),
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
            ("AXD4001", RuleExecutionMode::SourceFileScan),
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
            ("AXD11002", RuleExecutionMode::WorkspaceFileScan),
            ("AXD11003", RuleExecutionMode::WorkspaceFileScan),
            ("AXD12001", RuleExecutionMode::DependencyGraph),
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
                explanation: "Reports selected Rust workspaces where no package has a direct Axum dependency.",
                remediation: "Select the intended Axum package or add the direct axum dependency to the application package.",
            },
            ExpectedRule {
                id: "AXD0002",
                title: "Multiple Axum apps detected",
                category: Category::Project,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::Workspace,
                tags: &["project", "workspace"],
                docs_url_present: true,
                explanation: "Reports multi-package selections that contain more than one Axum application package.",
                remediation: "Run a focused package scan or keep workspace scanning only when multiple Axum apps are intentional.",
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
                explanation: "Reports application packages without a Cargo.lock file for reproducible builds.",
                remediation: "Commit Cargo.lock for application packages so CI and deployments resolve the same dependency graph.",
            },
            ExpectedRule {
                id: "AXD0005",
                title: "Workspace resolver not configured",
                category: Category::Project,
                severity: Severity::Info,
                confidence: Confidence::High,
                mode: RuleExecutionMode::Workspace,
                tags: &["project"],
                docs_url_present: true,
                explanation: "Reports workspaces that do not set an explicit Cargo feature resolver.",
                remediation: "Set workspace.resolver to 2 in the workspace manifest.",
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
                explanation: "Reports inline suppression directives that omit the configured reason field.",
                remediation: "Add reason=\"...\" to each suppression directive that is meant to remain.",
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
                explanation: "Reports source files that could not be parsed, so checks that read their syntax had to skip them.",
                remediation: "Fix the syntax error. If the file is valid Rust that the parser does not support, exclude it or lower this rule's severity.",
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
                explanation: "Reports inline suppression directives that did not match any diagnostic in the current run.",
                remediation: "Remove stale suppressions or update them to match a current diagnostic intentionally.",
            },
            ExpectedRule {
                id: "AXD1001",
                title: "Missing Tokio runtime",
                category: Category::Runtime,
                severity: Severity::Error,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["runtime", "tokio"],
                docs_url_present: true,
                explanation: "Reports Axum servers that appear to call axum::serve without a Tokio runtime marker.",
                remediation: "Initialize a Tokio runtime, usually with #[tokio::main] on the binary entry point.",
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
                explanation: "Reports axum::serve calls that do not appear to use graceful shutdown.",
                remediation: "Add graceful shutdown handling to axum::serve so in-flight requests can finish during termination.",
            },
            ExpectedRule {
                id: "AXD1004",
                title: "Hardcoded bind address or port",
                category: Category::Runtime,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["runtime", "config"],
                docs_url_present: true,
                explanation: "Reports source-level bind addresses or ports that look hardcoded.",
                remediation: "Load bind host and port from configuration or environment instead of hardcoding deployment values.",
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
                explanation: "Reports routers without a fallback handler.",
                remediation: "Register a fallback handler that returns a controlled 404 or error response.",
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
                explanation: "Reports duplicate routes by package, HTTP method, and canonical path.",
                remediation: "Remove or rename duplicate route registrations so each method and canonical path is unique.",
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
                explanation: "Reports applications without an obvious health endpoint.",
                remediation: "Add a health endpoint or configure the rule off when another health signal is used.",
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
                explanation: "Reports applications without an obvious readiness endpoint.",
                remediation: "Add a readiness endpoint or configure the rule off when readiness is handled outside Axum.",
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
                explanation: "Reports legacy Axum path capture syntax when resolved dependencies include Axum 0.8 or newer.",
                remediation: "Rewrite legacy :id and *path captures to Axum 0.8 brace syntax.",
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
                explanation: "Reports router layers that are applied before later routes are registered.",
                remediation: "Move route-specific layers after the routes they should wrap or apply middleware at the intended router scope.",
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
                explanation: "Reports route_layer calls on routers with no routes.",
                remediation: "Call route_layer after at least one route is registered or use layer for router-wide middleware.",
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
                explanation: "Reports applications that do not appear to install TraceLayer middleware.",
                remediation: "Install TraceLayer or equivalent request tracing middleware.",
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
                explanation: "Reports applications that do not appear to install request ID middleware.",
                remediation: "Install request ID middleware or configure the rule off when IDs are injected upstream.",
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
                explanation: "Reports served or exported routes that can wait without a confirmed request timeout.",
                remediation: "Apply request timeout middleware to the service after its last route is registered.",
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
                explanation: "Reports applications that do not appear to install request body limit middleware.",
                remediation: "Install a request body limit for browser-facing or untrusted request bodies.",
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
                explanation: "Reports permissive CORS configuration in production-like profiles.",
                remediation: "Configure explicit allowed origins, methods, and headers for browser-facing APIs.",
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
                explanation: "Reports CORS policies that combine wildcard origins with credentials.",
                remediation: "Use explicit origins when credentials are allowed, or disable credentialed CORS.",
            },
            ExpectedRule {
                id: "AXD4001",
                title: "Missing tracing subscriber initialization",
                category: Category::Observability,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["observability", "tracing"],
                docs_url_present: true,
                explanation: "Reports applications that do not appear to initialize a tracing subscriber.",
                remediation: "Initialize tracing_subscriber or an equivalent subscriber before serving requests.",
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
                explanation: "Reports println! or eprintln! calls in request handlers and server startup or shutdown code.",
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
                remediation: "Construct database pools during application startup and inject shared state into handlers.",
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
                remediation: "Construct and reuse reqwest clients during application startup or shared state initialization.",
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
                explanation: "Reports async reqwest clients built without a visible total timeout. Individual requests can still set their own deadline.",
                remediation: "Set ClientBuilder::timeout, or set RequestBuilder::timeout on every request the client sends.",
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
                remediation: "Read environment configuration at startup and pass typed config into handlers.",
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
                explanation: "Reports hardcoded secret-like assignments without exposing literal secret values.",
                remediation: "Move secrets to environment, a secret manager, or local-only ignored configuration files.",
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
                remediation: "Return structured errors from handlers instead of panicking on unwrap or expect.",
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
                remediation: "Replace placeholders with implemented behavior before exposing the route.",
            },
            ExpectedRule {
                id: "AXD8004",
                title: "panic in handler or service",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["errors"],
                docs_url_present: true,
                explanation: "Reports panic calls inside route handlers or service-like functions.",
                remediation: "Return typed errors or fallback responses instead of panicking in request paths.",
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
                explanation: "Reports mutating routes without configured authentication markers.",
                remediation: "Add a configured auth extractor or auth middleware to mutating routes.",
            },
            ExpectedRule {
                id: "AXD11002",
                title: "Dockerfile uses latest tag",
                category: Category::Deployment,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::WorkspaceFileScan,
                tags: &["deployment", "docker"],
                docs_url_present: true,
                explanation: "Reports Dockerfiles that use the floating latest image tag.",
                remediation: "Pin Docker base images to explicit versions or digests.",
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
                explanation: "Reports Dockerfiles that run or build debug artifacts.",
                remediation: "Build and run release artifacts in Docker images intended for deployment.",
            },
            ExpectedRule {
                id: "AXD12001",
                title: "Duplicate core runtime crates",
                category: Category::DependencyHygiene,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::DependencyGraph,
                tags: &["dependencies"],
                docs_url_present: true,
                explanation: "Reports duplicate core runtime crates that can indicate dependency hygiene issues.",
                remediation: "Align runtime crate versions or remove duplicate direct dependencies where possible.",
            },
        ]
    }
}
