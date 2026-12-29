use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

/// Diagnostic severity.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Informational output that does not require action.
    #[default]
    Info,
    /// A likely issue that should be reviewed.
    Warn,
    /// A problem that should fail a production-readiness run.
    Error,
    /// A critical issue. Reserved for rules with very high confidence and impact.
    Critical,
}

impl Severity {
    /// Returns true when this severity should fail for the provided threshold.
    #[must_use]
    pub const fn fails_threshold(self, threshold: FailOn) -> bool {
        match threshold {
            FailOn::Off => false,
            FailOn::Info => matches!(
                self,
                Severity::Info | Severity::Warn | Severity::Error | Severity::Critical
            ),
            FailOn::Warn => matches!(self, Severity::Warn | Severity::Error | Severity::Critical),
            FailOn::Error => matches!(self, Severity::Error | Severity::Critical),
            FailOn::Critical => matches!(self, Severity::Critical),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warn => "warn",
            Severity::Error => "error",
            Severity::Critical => "critical",
        }
    }
}

/// Exit threshold for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FailOn {
    Off,
    Info,
    Warn,
    #[default]
    Error,
    Critical,
}

impl FailOn {
    #[must_use]
    pub const fn for_profile(profile: Profile) -> Self {
        match profile {
            Profile::Ci => Self::Warn,
            Profile::Dev
            | Profile::Prod
            | Profile::PublicApi
            | Profile::InternalApi
            | Profile::Saas => Self::Error,
        }
    }
}

/// Heuristic confidence for a finding.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    #[default]
    High,
}

/// Rule category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "PascalCase")]
pub enum Category {
    Project,
    Runtime,
    Router,
    Middleware,
    Observability,
    Database,
    HttpClient,
    Config,
    Errors,
    Security,
    Testing,
    Deployment,
    DependencyHygiene,
    Performance,
    Extensions,
}

impl Category {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Runtime => "Runtime",
            Self::Router => "Router",
            Self::Middleware => "Middleware",
            Self::Observability => "Observability",
            Self::Database => "Database",
            Self::HttpClient => "HttpClient",
            Self::Config => "Config",
            Self::Errors => "Errors",
            Self::Security => "Security",
            Self::Testing => "Testing",
            Self::Deployment => "Deployment",
            Self::DependencyHygiene => "DependencyHygiene",
            Self::Performance => "Performance",
            Self::Extensions => "Extensions",
        }
    }
}

/// Runtime strictness profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    Dev,
    Ci,
    #[default]
    Prod,
    PublicApi,
    InternalApi,
    Saas,
}

impl Profile {
    #[must_use]
    pub const fn is_production_like(self) -> bool {
        matches!(self, Self::Ci | Self::Prod | Self::PublicApi | Self::Saas)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Ci => "ci",
            Self::Prod => "prod",
            Self::PublicApi => "public-api",
            Self::InternalApi => "internal-api",
            Self::Saas => "saas",
        }
    }
}

/// Output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Human,
    Json,
    Sarif,
}

/// Source location for a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpan {
    pub file: Utf8PathBuf,
    pub line: usize,
    pub column: usize,
}

impl SourceSpan {
    #[must_use]
    pub fn new(file: impl Into<Utf8PathBuf>, line: usize, column: usize) -> Self {
        Self {
            file: file.into(),
            line,
            column,
        }
    }

    #[must_use]
    pub fn point_range(&self, fact: Option<String>) -> SourceRange {
        SourceRange {
            file: self.file.clone(),
            start: SourcePosition {
                line: self.line,
                column: self.column,
            },
            end: SourcePosition {
                line: self.line,
                column: self.column.saturating_add(1),
            },
            fact,
        }
    }
}

/// One side of a source range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePosition {
    pub line: usize,
    pub column: usize,
}

/// Precise source range suitable for editor diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRange {
    pub file: Utf8PathBuf,
    pub start: SourcePosition,
    pub end: SourcePosition,
    pub fact: Option<String>,
}

impl SourceRange {
    #[must_use]
    pub fn new(
        file: impl Into<Utf8PathBuf>,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        fact: Option<String>,
    ) -> Self {
        Self {
            file: file.into(),
            start: SourcePosition {
                line: start_line,
                column: start_column,
            },
            end: SourcePosition {
                line: end_line,
                column: end_column,
            },
            fact,
        }
    }

    #[must_use]
    pub fn start_span(&self) -> SourceSpan {
        SourceSpan::new(self.file.clone(), self.start.line, self.start.column)
    }
}

/// Evidence supporting a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: String,
    pub value: String,
}

impl Evidence {
    #[must_use]
    pub fn new(kind: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            value: value.into(),
        }
    }
}

/// A single finding produced by a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub id: String,
    pub severity: Severity,
    pub confidence: Confidence,
    pub title: String,
    pub message: String,
    pub category: Category,
    pub package: Option<String>,
    pub span: Option<SourceSpan>,
    pub range: Option<SourceRange>,
    pub evidence: Vec<Evidence>,
    pub help: Vec<String>,
    pub docs_url: Option<String>,
    pub tags: Vec<String>,
    pub fingerprint: String,
    pub suggested_fix: Option<String>,
}

impl Diagnostic {
    #[must_use]
    pub fn builder(
        id: impl Into<String>,
        title: impl Into<String>,
        category: Category,
        severity: Severity,
    ) -> DiagnosticBuilder {
        let id = id.into();
        DiagnosticBuilder {
            diagnostic: Self {
                fingerprint: id.clone(),
                id,
                severity,
                confidence: Confidence::High,
                title: title.into(),
                message: String::new(),
                category,
                package: None,
                span: None,
                range: None,
                evidence: Vec::new(),
                help: Vec::new(),
                docs_url: None,
                tags: Vec::new(),
                suggested_fix: None,
            },
        }
    }
}

/// Builder for diagnostics.
#[derive(Debug, Clone)]
pub struct DiagnosticBuilder {
    diagnostic: Diagnostic,
}

impl DiagnosticBuilder {
    #[must_use]
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.diagnostic.message = message.into();
        self
    }

    #[must_use]
    pub fn package(mut self, package: impl Into<String>) -> Self {
        self.diagnostic.package = Some(package.into());
        self
    }

    #[must_use]
    pub fn span(mut self, span: SourceSpan) -> Self {
        if self.diagnostic.range.is_none() {
            self.diagnostic.range = Some(span.point_range(Some("diagnostic-span".to_string())));
        }
        self.diagnostic.span = Some(span);
        self
    }

    #[must_use]
    pub fn range(mut self, range: SourceRange) -> Self {
        self.diagnostic.span = Some(range.start_span());
        self.diagnostic.range = Some(range);
        self
    }

    /// Override the rule's default severity for this finding.
    #[must_use]
    pub const fn severity(mut self, severity: Severity) -> Self {
        self.diagnostic.severity = severity;
        self
    }

    #[must_use]
    pub const fn confidence(mut self, confidence: Confidence) -> Self {
        self.diagnostic.confidence = confidence;
        self
    }

    #[must_use]
    pub fn evidence(mut self, kind: impl Into<String>, value: impl Into<String>) -> Self {
        self.diagnostic.evidence.push(Evidence::new(kind, value));
        self
    }

    #[must_use]
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.diagnostic.help.push(help.into());
        self
    }

    #[must_use]
    pub fn docs_url(mut self, docs_url: impl Into<String>) -> Self {
        self.diagnostic.docs_url = Some(docs_url.into());
        self
    }

    #[must_use]
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.diagnostic.tags.push(tag.into());
        self
    }

    #[must_use]
    pub fn suggested_fix(mut self, fix: impl Into<String>) -> Self {
        self.diagnostic.suggested_fix = Some(fix.into());
        self
    }

    #[must_use]
    pub fn fingerprint(mut self, fingerprint: impl Into<String>) -> Self {
        self.diagnostic.fingerprint = fingerprint.into();
        self
    }

    #[must_use]
    pub fn build(mut self) -> Diagnostic {
        if self.diagnostic.fingerprint == self.diagnostic.id {
            let mut parts = vec![self.diagnostic.id.clone()];
            if let Some(package) = &self.diagnostic.package {
                parts.push(package.clone());
            }
            if let Some(span) = &self.diagnostic.span {
                parts.push(span.file.to_string());
                parts.push(span.line.to_string());
            }
            parts.push(normalize_fingerprint_part(&self.diagnostic.title));
            self.diagnostic.fingerprint = parts.join(":");
        }
        self.diagnostic
    }
}

fn normalize_fingerprint_part(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .collect::<String>()
}

/// Summary counts for a run.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub critical: usize,
    pub error: usize,
    pub warn: usize,
    pub info: usize,
    pub suppressed: usize,
    pub baseline_ignored: usize,
    pub baseline_stale: usize,
}

impl Summary {
    #[must_use]
    pub fn from_diagnostics(diagnostics: &[Diagnostic]) -> Self {
        let mut summary = Self::default();
        for diagnostic in diagnostics {
            match diagnostic.severity {
                Severity::Critical => summary.critical += 1,
                Severity::Error => summary.error += 1,
                Severity::Warn => summary.warn += 1,
                Severity::Info => summary.info += 1,
            }
        }
        summary
    }
}
