use super::Function;
use crate::{
    Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity, SourceSpan,
};

/// Checks for functions that the caller has identified as request handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandlerRule {
    DatabasePool,
    HttpClient,
    Environment,
    Unwrap,
    Placeholder,
    Panic,
}

impl HandlerRule {
    #[must_use]
    pub const fn spec(self, id: &'static str) -> RuleMetadataSpec {
        match self {
            Self::DatabasePool => RuleMetadataSpec {
                id,
                title: "Pool created inside handler",
                category: Category::Database,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["database", "sqlx"],
                explanation: "Reports database pool construction inside route handlers.",
                remediation: "Construct database pools during application startup and inject shared state into handlers.",
            },
            Self::HttpClient => RuleMetadataSpec {
                id,
                title: "reqwest Client created inside handler",
                category: Category::HttpClient,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["http-client", "reqwest"],
                explanation: "Reports reqwest Client construction inside route handlers.",
                remediation: "Construct and reuse reqwest clients during application startup or shared state initialization.",
            },
            Self::Unwrap => RuleMetadataSpec {
                id,
                title: "unwrap/expect in handler",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports unwrap or expect calls inside route handlers.",
                remediation: "Return structured errors from handlers instead of panicking on unwrap or expect.",
            },
            Self::Placeholder => RuleMetadataSpec {
                id,
                title: "todo/unimplemented in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports todo or unimplemented macros inside route handlers.",
                remediation: "Replace placeholders with implemented behavior before exposing the route.",
            },
            Self::Panic => RuleMetadataSpec {
                id,
                title: "panic in handler or service",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports panic calls inside route handlers or service-like functions.",
                remediation: "Return typed errors or fallback responses instead of panicking in request paths.",
            },
            Self::Environment => RuleMetadataSpec {
                id,
                title: "Environment variable read inside handler",
                category: Category::Config,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["config"],
                explanation: "Reports environment variable reads inside route handlers.",
                remediation:
                    "Read environment configuration at startup and pass typed config into handlers.",
            },
        }
    }

    /// The caller supplies framework-specific wording and remediation.
    #[must_use]
    pub fn check<M>(
        self,
        metadata: &RuleMetadata<M>,
        handler: Function<'_>,
        message: &str,
        help: &str,
    ) -> Option<Diagnostic> {
        let (patterns, slug): (&[&str], &str) = match self {
            Self::DatabasePool => (
                &[
                    "PgPool::connect",
                    "MySqlPool::connect",
                    "SqlitePool::connect",
                    "Pool::connect",
                    "PgPoolOptions::new().connect",
                    "MySqlPoolOptions::new().connect",
                    "SqlitePoolOptions::new().connect",
                ],
                "pool-in-handler",
            ),
            Self::HttpClient => (
                &["reqwest::Client::new", "Client::new()", "Client::builder()"],
                "reqwest-client-in-handler",
            ),
            Self::Unwrap => (&[".unwrap()", ".expect("], "unwrap-in-handler"),
            Self::Placeholder => (&["todo!()", "unimplemented!()"], "todo-in-handler"),
            Self::Panic => (&["panic!("], "panic-in-handler"),
            Self::Environment => (&["std::env::var", "env::var("], "env-var-in-handler"),
        };
        let needle = patterns
            .iter()
            .find(|pattern| handler.body.contains(**pattern))?;
        Some(
            metadata
                .diagnostic_builder()
                .package(handler.package)
                .span(SourceSpan::new(handler.path, handler.start_line, 1))
                .message(message)
                .evidence("handler", format!("{} contains `{needle}`", handler.name))
                .help(help)
                .fingerprint(format!(
                    "{}:{}:{}:{}:{slug}",
                    metadata.id, handler.package, handler.path, handler.name
                ))
                .build(),
        )
    }
}
