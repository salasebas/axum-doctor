use crate::config::DoctorConfig;
use crate::model::{
    Category, Confidence, Diagnostic, DiagnosticBuilder, ProjectSnapshot, Severity,
};

const DOCS_REPOSITORY_ROOT: &str = "https://github.com/salasebas/axum-doctor/blob/main";

/// Documentation location for a rule.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleDocs {
    /// Built-in rule documentation at `docs/rules/<RULE_ID>.md`.
    BuiltIn,
    /// Local repository path, relative to the crate root.
    LocalPath(&'static str),
    /// External documentation URL.
    ExternalUrl(&'static str),
    /// Documentation is intentionally absent for the stated reason.
    Missing { reason: &'static str },
}

/// Static fact layer a rule is expected to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleExecutionMode {
    Workspace,
    WorkspaceFileScan,
    DependencyGraph,
    SourceFileScan,
    RouteIndex,
    RouteTree,
    HandlerBody,
}

impl RuleExecutionMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::WorkspaceFileScan => "workspace-file-scan",
            Self::DependencyGraph => "dependency-graph",
            Self::SourceFileScan => "source-file-scan",
            Self::RouteIndex => "route-index",
            Self::RouteTree => "route-tree",
            Self::HandlerBody => "handler-body",
        }
    }

    #[must_use]
    #[allow(dead_code)]
    pub const fn permits_raw_source_scan(self) -> bool {
        matches!(self, Self::SourceFileScan | Self::HandlerBody)
    }
}

#[allow(dead_code)]
impl RuleDocs {
    #[must_use]
    pub const fn built_in() -> Self {
        Self::BuiltIn
    }

    #[must_use]
    pub const fn local_path(path: &'static str) -> Self {
        Self::LocalPath(path)
    }

    #[must_use]
    pub const fn external_url(url: &'static str) -> Self {
        Self::ExternalUrl(url)
    }

    #[must_use]
    pub const fn missing(reason: &'static str) -> Self {
        Self::Missing { reason }
    }

    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::BuiltIn | Self::LocalPath(_) => "local",
            Self::ExternalUrl(_) => "url",
            Self::Missing { .. } => "missing",
        }
    }
}

/// Rule metadata shown by `rules` and `explain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMetadata {
    pub id: &'static str,
    pub title: &'static str,
    pub category: Category,
    pub default_severity: Severity,
    pub default_confidence: Confidence,
    pub tags: &'static [&'static str],
    pub execution_mode: RuleExecutionMode,
    pub docs: RuleDocs,
    pub explanation: &'static str,
    pub remediation: &'static str,
}

impl RuleMetadata {
    /// Returns the local docs path for this rule when documentation is local.
    #[must_use]
    #[allow(dead_code)]
    pub const fn docs_path(&self) -> Option<&'static str> {
        match self.docs {
            RuleDocs::BuiltIn => None,
            RuleDocs::LocalPath(path) => Some(path),
            RuleDocs::ExternalUrl(_) | RuleDocs::Missing { .. } => None,
        }
    }

    /// Returns the public documentation URL for this rule when available.
    #[must_use]
    pub fn docs_url(&self) -> Option<String> {
        match self.docs {
            RuleDocs::BuiltIn => Some(format!("{DOCS_REPOSITORY_ROOT}/docs/rules/{}.md", self.id)),
            RuleDocs::LocalPath(path) => Some(format!("{DOCS_REPOSITORY_ROOT}/{path}")),
            RuleDocs::ExternalUrl(url) => Some(url.to_string()),
            RuleDocs::Missing { .. } => None,
        }
    }

    /// Returns the reason documentation is intentionally absent, if any.
    #[must_use]
    pub const fn docs_missing_reason(&self) -> Option<&'static str> {
        match self.docs {
            RuleDocs::Missing { reason } => Some(reason),
            RuleDocs::BuiltIn | RuleDocs::LocalPath(_) | RuleDocs::ExternalUrl(_) => None,
        }
    }

    /// Returns the repository-relative docs path that invariant tests should check.
    #[must_use]
    pub fn required_docs_path(&self) -> Option<String> {
        match self.docs {
            RuleDocs::BuiltIn => Some(format!("docs/rules/{}.md", self.id)),
            RuleDocs::LocalPath(path) => Some(path.to_string()),
            RuleDocs::ExternalUrl(_) | RuleDocs::Missing { .. } => None,
        }
    }

    /// Creates a diagnostic builder populated from rule metadata.
    #[must_use]
    pub fn diagnostic_builder(&self) -> DiagnosticBuilder {
        let mut builder =
            Diagnostic::builder(self.id, self.title, self.category, self.default_severity)
                .confidence(self.default_confidence)
                .tag(self.category.as_str());

        if let Some(docs_url) = self.docs_url() {
            builder = builder.docs_url(docs_url);
        }
        for tag in self.tags {
            if *tag != self.category.as_str() {
                builder = builder.tag(*tag);
            }
        }
        builder
    }
}

/// Context passed to rule checks.
#[derive(Debug, Clone, Copy)]
pub struct RuleContext<'a> {
    pub project: &'a ProjectSnapshot,
    pub config: &'a DoctorConfig,
}

/// A built-in rule definition.
#[derive(Debug, Clone)]
pub struct RuleDefinition {
    pub metadata: RuleMetadata,
    pub check: fn(&RuleContext<'_>, &RuleMetadata) -> Vec<Diagnostic>,
}

impl RuleDefinition {
    #[must_use]
    pub fn run(&self, context: &RuleContext<'_>) -> Vec<Diagnostic> {
        (self.check)(context, &self.metadata)
    }
}

/// Registry of built-in rules.
#[derive(Debug, Clone, Default)]
pub struct RuleRegistry {
    rules: Vec<RuleDefinition>,
}

impl RuleRegistry {
    #[must_use]
    pub fn new(rules: Vec<RuleDefinition>) -> Self {
        Self { rules }
    }

    #[must_use]
    pub fn rules(&self) -> &[RuleDefinition] {
        &self.rules
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&RuleDefinition> {
        self.rules.iter().find(|rule| rule.metadata.id == id)
    }

    #[must_use]
    pub fn run(&self, context: &RuleContext<'_>) -> Vec<Diagnostic> {
        self.rules
            .iter()
            .flat_map(|rule| rule.run(context))
            .collect()
    }
}
