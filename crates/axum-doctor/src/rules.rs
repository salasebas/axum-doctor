mod authentication;
mod body_limits;
mod config;
mod container_files;
mod cors;
mod deployment;
mod empty_body;
mod exits;
mod handlers;
mod health;
mod helpers;
mod inbound;
mod middleware;
mod observability;
mod ordering;
mod outbound;
mod project;
mod registry;
mod routing;
mod runtime;

use std::cell::OnceCell;

use crate::model::ProjectSnapshot;

use inbound::{FunctionIndex, Inbound};

pub(crate) use handlers::PANIC_IN_HANDLER;
pub(crate) use project::UNPARSED_SOURCE;
pub(crate) use registry::build_registry;
pub use registry::built_in_rules;

pub(crate) const AXUM: &str = "axum";

pub(crate) struct RuleProject<'p> {
    snapshot: &'p ProjectSnapshot,
    internal_listeners: &'p [String],
    functions: OnceCell<FunctionIndex<'p>>,
    inbound: OnceCell<Inbound>,
}

impl<'p> RuleProject<'p> {
    pub(crate) const fn new(
        snapshot: &'p ProjectSnapshot,
        internal_listeners: &'p [String],
    ) -> Self {
        Self {
            snapshot,
            internal_listeners,
            functions: OnceCell::new(),
            inbound: OnceCell::new(),
        }
    }

    fn functions(&self) -> &FunctionIndex<'p> {
        self.functions
            .get_or_init(|| FunctionIndex::new(self.snapshot))
    }

    fn inbound(&self) -> &Inbound {
        self.inbound.get_or_init(|| {
            inbound::inbound(self.snapshot, self.functions(), self.internal_listeners)
        })
    }

    fn services(&self) -> &[inbound::Service] {
        &self.inbound().services
    }

    fn applications(&self) -> &[inbound::Application] {
        &self.inbound().applications
    }
}

impl std::ops::Deref for RuleProject<'_> {
    type Target = ProjectSnapshot;

    fn deref(&self) -> &Self::Target {
        self.snapshot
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
            ("AXD1005", RuleExecutionMode::HandlerBody),
            ("AXD2003", RuleExecutionMode::RouteIndex),
            ("AXD2006", RuleExecutionMode::RouteIndex),
            ("AXD2009", RuleExecutionMode::RouteIndex),
            ("AXD2011", RuleExecutionMode::RouteTree),
            ("AXD2012", RuleExecutionMode::RouteIndex),
            ("AXD3006", RuleExecutionMode::SourceFileScan),
            ("AXD3007", RuleExecutionMode::SourceFileScan),
            ("AXD3008", RuleExecutionMode::SourceFileScan),
            ("AXD3009", RuleExecutionMode::SourceFileScan),
            ("AXD3010", RuleExecutionMode::SourceFileScan),
            ("AXD4004", RuleExecutionMode::SourceFileScan),
            ("AXD5002", RuleExecutionMode::HandlerBody),
            ("AXD5004", RuleExecutionMode::SourceFileScan),
            ("AXD6001", RuleExecutionMode::HandlerBody),
            ("AXD6003", RuleExecutionMode::SourceFileScan),
            ("AXD8002", RuleExecutionMode::HandlerBody),
            ("AXD8003", RuleExecutionMode::HandlerBody),
            ("AXD8004", RuleExecutionMode::HandlerBody),
            ("AXD8006", RuleExecutionMode::SourceFileScan),
            ("AXD9001", RuleExecutionMode::HandlerBody),
            ("AXD9002", RuleExecutionMode::SourceFileScan),
            ("AXD11004", RuleExecutionMode::Workspace),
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
                explanation: "Reports workspaces where no member depends directly on `axum`.",
                remediation: "Check the workspace path and the app's `axum` dependency in `Cargo.toml`.",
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
                id: "AXD1005",
                title: "Blocking work on an async worker",
                category: Category::Runtime,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["runtime", "performance"],
                docs_url_present: true,
                explanation: "Password hashing, child processes, thread sleeps and blocking HTTP calls in a handler hold a Tokio worker, which delays unrelated requests.",
                remediation: "Move the blocking work into `tokio::task::spawn_blocking`, or use an async API.",
            },
            ExpectedRule {
                id: "AXD2003",
                title: "Conflicting routes",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router"],
                docs_url_present: true,
                explanation: "Axum panics when two registrations on one router repeat a method or match the same path in conflicting ways.",
                remediation: "Register each method once per path and use the same capture name at each position. Change a literal segment to separate routes.",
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
                explanation: "Reports applications that run in a container without a health endpoint.",
                remediation: "Add a liveness endpoint such as `/health` or list the existing path in `detect.health_paths`.",
            },
            ExpectedRule {
                id: "AXD2009",
                title: "Path capture syntax from another Axum version",
                category: Category::Router,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router", "axum-0.8"],
                docs_url_present: true,
                explanation: "Axum 0.8 captures path segments with braces. Earlier versions use `:id` and `*path`.",
                remediation: "Use `{id}` and `{*path}` with Axum 0.8 or later, and `:id` and `*path` with earlier versions.",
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
                remediation: "Register routes before calling `route_layer`. Use `Router::layer` to wrap a fallback.",
            },
            ExpectedRule {
                id: "AXD2012",
                title: "Router panics while it is built",
                category: Category::Router,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::RouteIndex,
                tags: &["router"],
                docs_url_present: true,
                explanation: "Axum panics on paths without a leading slash, merged routers that both have a fallback and, since 0.8, nesting at the root.",
                remediation: "Start each path with `/`, keep one fallback per merged router and use `merge` instead of nesting at the root.",
            },
            ExpectedRule {
                id: "AXD3006",
                title: "CORS credentials with a wildcard",
                category: Category::Middleware,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "security", "cors"],
                docs_url_present: true,
                explanation: "tower-http panics when a policy combines credentials with any origin, method, request header or exposed header.",
                remediation: "Disable credentials or use `CorsLayer::new()` with explicit origins, methods and headers.",
            },
            ExpectedRule {
                id: "AXD3008",
                title: "Upload limit above the default body limit",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "uploads"],
                docs_url_present: true,
                explanation: "Reports multipart uploads whose own size limit exceeds the 2 MiB Axum still enforces.",
                remediation: "Set `DefaultBodyLimit::max(bytes)` on the upload route to at least the size the handler accepts.",
            },
            ExpectedRule {
                id: "AXD3009",
                title: "Oversized upload reported as a bad request",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "uploads"],
                docs_url_present: true,
                explanation: "Reports handlers that turn every `MultipartError` into status 400, including the 413 for an oversized body.",
                remediation: "Return the status from `MultipartError::status()` or convert the error with `into_response()`.",
            },
            ExpectedRule {
                id: "AXD3007",
                title: "Rejecting layer outside CORS",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["middleware", "cors"],
                docs_url_present: true,
                explanation: "Responses from a layer outside `CorsLayer` have no CORS headers, so browsers hide their status.",
                remediation: "Apply `CorsLayer` after these layers, or list it before them in `ServiceBuilder`.",
            },
            ExpectedRule {
                id: "AXD3010",
                title: "Router call without effect",
                category: Category::Middleware,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["router", "middleware"],
                docs_url_present: true,
                explanation: "Reports path normalization applied after routing and 405 fallbacks set before their routes.",
                remediation: "Wrap the finished router in `NormalizePathLayer`. Call `method_not_allowed_fallback` after the last route.",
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
                id: "AXD5004",
                title: "Remote call inside a transaction",
                category: Category::Database,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["database", "http-client"],
                docs_url_present: true,
                explanation: "Reports HTTP and mail calls made while a database transaction is open.",
                remediation: "Make the remote call before `begin()` or after `commit()`.",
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
                explanation: "Reports `reqwest` client or builder creation in route handlers.",
                remediation: "Create the reqwest client at startup and share it across handlers.",
            },
            ExpectedRule {
                id: "AXD6003",
                title: "Upstream response status not checked",
                category: Category::HttpClient,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["http-client", "reqwest"],
                docs_url_present: true,
                explanation: "Reports `reqwest` responses that are read or treated as a success without checking the HTTP status.",
                remediation: "Call `error_for_status()` on the response, or check `status()` before you use it.",
            },
            ExpectedRule {
                id: "AXD8002",
                title: "Awaited call unwrapped in handler",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["errors"],
                docs_url_present: true,
                explanation: "Reports `unwrap` and `expect` on awaited calls that can fail while a handler runs.",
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
                id: "AXD8006",
                title: "Body in a 204 or 304 response",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["errors", "http"],
                docs_url_present: true,
                explanation: "Reports 204 and 304 responses that are built with a body.",
                remediation: "Return only the status, or use a status that allows a body.",
            },
            ExpectedRule {
                id: "AXD9001",
                title: "Mutating routes without authentication",
                category: Category::Security,
                severity: Severity::Warn,
                confidence: Confidence::Medium,
                mode: RuleExecutionMode::HandlerBody,
                tags: &["security", "auth"],
                docs_url_present: true,
                explanation: "Reports applications that change data and have no recognized authentication in their source.",
                remediation: "Add authentication. If it exists, register its names in `detect.auth_extractors` or `detect.auth_middleware`, or list intentional public routes in `detect.public_paths`.",
            },
            ExpectedRule {
                id: "AXD9002",
                title: "Secret with a fallback in the source",
                category: Category::Security,
                severity: Severity::Error,
                confidence: Confidence::High,
                mode: RuleExecutionMode::SourceFileScan,
                tags: &["security", "secrets"],
                docs_url_present: true,
                explanation: "Reports environment secrets that fall back to a string in the source.",
                remediation: "Fail at startup when the variable is missing, or generate a random value.",
            },
            ExpectedRule {
                id: "AXD11004",
                title: "Release profile aborts on panic",
                category: Category::Deployment,
                severity: Severity::Warn,
                confidence: Confidence::High,
                mode: RuleExecutionMode::Workspace,
                tags: &["deployment", "panic"],
                docs_url_present: true,
                explanation: "With `panic = \"abort\"`, a panic in one request stops the server and every other request in progress.",
                remediation: "Remove `panic = \"abort\"` from `[profile.release]`. If another binary needs it, set it in a custom profile for that binary.",
            },
        ]
    }
}
