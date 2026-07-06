use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use semver::Version;
use serde::{Deserialize, Serialize};

/// Stable schema version used by machine-readable output.
pub const OUTPUT_SCHEMA_VERSION: &str = "1";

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

/// Report mode used by machine-readable output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ReportMode {
    #[default]
    Check,
    Editor,
    IntroducedOnly,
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

/// A single finding produced by `axum-doctor`.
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

/// Basic scan counters used by human verbose output.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStats {
    pub packages_selected: usize,
    pub source_files_scanned: usize,
    pub routes_detected: usize,
}

/// Diff metadata attached to introduced-only reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DiffMetadata {
    pub base: Option<String>,
    pub head: Option<String>,
    pub changed_files: Vec<Utf8PathBuf>,
    pub changed_ranges: Vec<SourceRange>,
    pub base_diagnostic_count: usize,
    pub current_diagnostic_count: usize,
    pub introduced_diagnostic_count: usize,
    pub unchanged_diagnostic_count: usize,
    pub scoped_out_diagnostic_count: usize,
}

/// Diagnostics collected during a doctor run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub version: String,
    pub tool: ToolInfo,
    pub workspace_root: Utf8PathBuf,
    pub profile: Profile,
    pub fail_on: FailOn,
    pub summary: Summary,
    pub diagnostics: Vec<Diagnostic>,
    mode: ReportMode,
    diff: Option<DiffMetadata>,
}

impl DoctorReport {
    #[must_use]
    pub fn new(
        workspace_root: impl Into<Utf8PathBuf>,
        profile: Profile,
        fail_on: FailOn,
        diagnostics: Vec<Diagnostic>,
    ) -> Self {
        let summary = Summary::from_diagnostics(&diagnostics);
        Self {
            version: OUTPUT_SCHEMA_VERSION.to_string(),
            tool: ToolInfo {
                name: "cargo-axum-doctor".to_string(),
                version: crate::VERSION.to_string(),
            },
            workspace_root: workspace_root.into(),
            profile,
            fail_on,
            summary,
            diagnostics,
            mode: ReportMode::Check,
            diff: None,
        }
    }

    #[must_use]
    pub fn has_failures(&self, fail_on: FailOn) -> bool {
        self.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity.fails_threshold(fail_on))
    }

    pub(crate) fn replace_diagnostics(&mut self, diagnostics: Vec<Diagnostic>) {
        let mut summary = Summary::from_diagnostics(&diagnostics);
        summary.suppressed = self.summary.suppressed;
        summary.baseline_ignored = self.summary.baseline_ignored;
        summary.baseline_stale = self.summary.baseline_stale;
        self.diagnostics = diagnostics;
        self.summary = summary;
    }

    pub(crate) fn mark_introduced_only(&mut self, diff: DiffMetadata) {
        self.mode = ReportMode::IntroducedOnly;
        self.diff = Some(diff);
    }

    pub(crate) fn mark_editor(&mut self) {
        self.mode = ReportMode::Editor;
        self.diff = None;
    }

    pub(crate) const fn mode(&self) -> ReportMode {
        self.mode
    }

    pub(crate) fn diff(&self) -> Option<&DiffMetadata> {
        self.diff.as_ref()
    }
}

/// Tool metadata in JSON output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInfo {
    pub name: String,
    pub version: String,
}

/// Workspace information from Cargo metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub root: Utf8PathBuf,
    pub manifest_path: Utf8PathBuf,
    pub packages: Vec<PackageInfo>,
    pub selected_packages: Vec<String>,
    pub cargo_lock_exists: bool,
    pub workspace_resolver: Option<String>,
}

impl WorkspaceInfo {
    pub fn selected(&self) -> impl Iterator<Item = &PackageInfo> {
        self.packages
            .iter()
            .filter(|package| self.selected_packages.contains(&package.name))
    }

    #[must_use]
    pub fn axum_packages(&self) -> Vec<&PackageInfo> {
        self.packages
            .iter()
            .filter(|package| package.depends_on_axum)
            .collect()
    }
}

/// Package information relevant to Axum analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageInfo {
    pub name: String,
    pub version: String,
    pub manifest_path: Utf8PathBuf,
    pub package_root: Utf8PathBuf,
    pub targets: Vec<TargetInfo>,
    pub direct_dependencies: Vec<String>,
    pub depends_on_axum: bool,
    pub axum_version: Option<Version>,
}

impl PackageInfo {
    #[must_use]
    pub fn has_binary_target(&self) -> bool {
        self.targets.iter().any(|target| target.is_binary())
    }
}

/// Cargo target information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetInfo {
    pub name: String,
    pub kind: Vec<String>,
    pub src_path: Utf8PathBuf,
}

impl TargetInfo {
    #[must_use]
    pub fn is_binary(&self) -> bool {
        self.kind.iter().any(|kind| kind == "bin")
    }
}

/// Dependency versions indexed by crate name.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyIndex {
    pub versions: BTreeMap<String, BTreeSet<String>>,
}

impl DependencyIndex {
    #[must_use]
    pub fn versions_for(&self, crate_name: &str) -> Option<&BTreeSet<String>> {
        self.versions.get(crate_name)
    }

    #[cfg(feature = "unstable-api")]
    #[must_use]
    pub fn contains(&self, crate_name: &str) -> bool {
        self.versions.contains_key(crate_name)
    }
}

/// Rust source index.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SourceIndex {
    pub files: Vec<SourceFile>,
    pub suppressions: Vec<Suppression>,
}

impl SourceIndex {
    pub fn package_files<'a>(&'a self, package: &'a str) -> impl Iterator<Item = &'a SourceFile> {
        self.files
            .iter()
            .filter(move |file| file.package == package)
    }

    #[must_use]
    pub fn contains_any(&self, package: &str, needles: &[&str]) -> bool {
        self.package_files(package)
            .any(|file| needles.iter().any(|needle| file.text.contains(needle)))
    }
}

/// One source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub package: String,
    pub path: Utf8PathBuf,
    pub relative_path: Utf8PathBuf,
    pub module_path: Vec<String>,
    pub text: String,
    pub parsed: bool,
    pub parse_error: Option<String>,
    pub modules: Vec<ModuleDeclaration>,
    pub uses: Vec<UseImport>,
    pub functions: Vec<FunctionInfo>,
    pub overlay_version: Option<String>,
    pub content_hash: String,
}

impl SourceFile {
    #[cfg(feature = "unstable-api")]
    #[must_use]
    pub fn line_text(&self, line: usize) -> Option<&str> {
        self.text.lines().nth(line.saturating_sub(1))
    }

    #[must_use]
    pub fn span_at(&self, line: usize, column: usize) -> SourceSpan {
        SourceSpan::new(self.relative_path.clone(), line, column)
    }
}

/// Module declaration found in a Rust source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleDeclaration {
    pub name: String,
    pub module_path: Vec<String>,
    pub kind: ModuleKind,
    pub span: SourceSpan,
}

/// Whether a module declaration is inline or resolved through Rust file layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModuleKind {
    Inline,
    FileBacked,
}

/// `use` or `pub use` item found in a source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseImport {
    pub module_path: Vec<String>,
    pub alias: String,
    pub target: Vec<String>,
    pub is_public: bool,
    pub is_glob: bool,
    pub span: SourceSpan,
}

/// Function-level source information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionInfo {
    pub name: String,
    pub module_path: Vec<String>,
    pub is_async: bool,
    pub start_line: usize,
    pub end_line: usize,
    pub body: String,
    pub signature: String,
    pub is_handler: bool,
}

impl FunctionInfo {
    #[must_use]
    pub const fn contains_line(&self, line: usize) -> bool {
        line >= self.start_line && line <= self.end_line
    }
}

/// In-memory file text supplied by editor or future LSP integrations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOverlay {
    pub path: Utf8PathBuf,
    pub text: String,
    pub version: String,
}

impl FileOverlay {
    #[must_use]
    pub fn new(
        path: impl Into<Utf8PathBuf>,
        text: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            text: text.into(),
            version: version.into(),
        }
    }
}

/// Cache inputs for editor and introduced-only scans.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanCacheKey {
    pub files: Vec<FileCacheKey>,
    pub config_hash: String,
    pub cargo_metadata_hash: String,
    pub graph_version: String,
}

/// Per-file cache input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCacheKey {
    pub package: String,
    pub path: Utf8PathBuf,
    pub content_hash: String,
    pub overlay_version: Option<String>,
}

/// Inline suppression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suppression {
    pub rule_id: String,
    pub file: Utf8PathBuf,
    pub start_line: usize,
    pub end_line: usize,
    pub reason: Option<String>,
    pub used: bool,
}

impl Suppression {
    #[must_use]
    pub fn matches(&self, diagnostic: &Diagnostic) -> bool {
        diagnostic.id == self.rule_id
            && diagnostic.span.as_ref().is_some_and(|span| {
                span.file == self.file && span.line >= self.start_line && span.line <= self.end_line
            })
    }
}

/// Discovered Axum routes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteIndex {
    pub routes: Vec<RouteInfo>,
    pub routers: Vec<RouterTopology>,
    pub unresolved_references: Vec<UnresolvedRouteReference>,
}

impl RouteIndex {
    pub fn package_routes<'a>(&'a self, package: &'a str) -> impl Iterator<Item = &'a RouteInfo> {
        self.routes
            .iter()
            .filter(move |route| route.package == package)
    }

    #[must_use]
    pub fn has_path(&self, paths: &[String]) -> bool {
        self.routes.iter().any(|route| paths.contains(&route.path))
    }

    #[must_use]
    pub fn package_has_fallback(&self, package: &str) -> bool {
        self.routers
            .iter()
            .filter(|router| router.package == package)
            .any(|router| !router.fallbacks.is_empty())
    }

    pub fn package_router_layers<'a>(
        &'a self,
        package: &'a str,
    ) -> impl Iterator<Item = &'a RouterLayer> {
        self.routers
            .iter()
            .filter(move |router| router.package == package)
            .flat_map(|router| router.router_layers.iter())
    }

    pub fn package_route_layers<'a>(
        &'a self,
        package: &'a str,
    ) -> impl Iterator<Item = &'a RouteLayer> {
        self.routers
            .iter()
            .filter(move |router| router.package == package)
            .flat_map(|router| router.route_layers.iter())
    }
}

/// HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Trace,
    Any,
}

impl HttpMethod {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
            Self::Trace => "TRACE",
            Self::Any => "ANY",
        }
    }

    #[must_use]
    pub const fn is_mutating(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Patch | Self::Delete)
    }
}

/// Route information extracted from source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteInfo {
    pub package: String,
    pub method: HttpMethod,
    pub router_id: String,
    pub declared_path: String,
    pub path: String,
    pub canonical_path: String,
    pub handler_name: Option<String>,
    pub handler_qualified_path: Option<String>,
    pub span: SourceSpan,
    pub layers: Vec<String>,
    pub route_layers: Vec<String>,
    pub router_layers: Vec<String>,
    pub state: Vec<String>,
    pub auth_markers: Vec<String>,
    pub confidence: Confidence,
}

/// Statically inferred Axum router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterTopology {
    pub id: String,
    pub package: String,
    pub label: Option<String>,
    pub span: SourceSpan,
    pub routes: Vec<RouteNode>,
    pub nested: Vec<NestedRouterEdge>,
    pub merges: Vec<MergeEdge>,
    pub fallbacks: Vec<FallbackInfo>,
    pub route_layers: Vec<RouteLayer>,
    pub router_layers: Vec<RouterLayer>,
    pub state: Vec<StateAttachment>,
    pub unresolved_references: Vec<UnresolvedRouteReference>,
    pub confidence: Confidence,
}

/// Route node within a router topology.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteNode {
    pub id: String,
    pub router_id: String,
    pub route: RouteInfo,
}

/// Nested router edge from one router expression to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedRouterEdge {
    pub parent_router_id: String,
    pub child_router_id: Option<String>,
    pub prefix: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
    pub unresolved_reference: Option<String>,
}

/// Merged router edge from one router expression to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeEdge {
    pub parent_router_id: String,
    pub child_router_id: Option<String>,
    pub span: SourceSpan,
    pub confidence: Confidence,
    pub unresolved_reference: Option<String>,
}

/// Fallback handler attached to a router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackInfo {
    pub router_id: String,
    pub handler: Option<String>,
    pub handler_qualified_path: Option<String>,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Route-layer middleware attached to routes that already exist at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteLayer {
    pub router_id: String,
    pub layer: String,
    pub span: SourceSpan,
    pub routes_before: usize,
    pub routes_after: usize,
    pub confidence: Confidence,
}

/// Router-layer middleware attached to routes that already exist at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterLayer {
    pub router_id: String,
    pub layer: String,
    pub span: SourceSpan,
    pub routes_before: usize,
    pub routes_after: usize,
    pub confidence: Confidence,
}

/// State value attached to a router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateAttachment {
    pub router_id: String,
    pub state: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Topology reference that static extraction could not resolve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedRouteReference {
    pub package: String,
    pub router_id: String,
    pub kind: UnresolvedRouteReferenceKind,
    pub reference: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Kind of unresolved route topology reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnresolvedRouteReferenceKind {
    Nest,
    Merge,
    Router,
}

/// Full project snapshot for rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSnapshot {
    pub workspace: WorkspaceInfo,
    pub dependencies: DependencyIndex,
    pub source_index: SourceIndex,
    pub route_index: RouteIndex,
    pub cache_key: ScanCacheKey,
}

/// Baseline file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub version: u8,
    pub created_at: String,
    pub tool_version: String,
    pub items: Vec<BaselineItem>,
}

/// One baseline item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineItem {
    pub fingerprint: String,
    pub rule_id: String,
    pub reason: Option<String>,
}
