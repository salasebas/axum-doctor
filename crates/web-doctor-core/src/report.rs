use std::marker::PhantomData;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use crate::{
    Category, Confidence, Diagnostic, Evidence, FailOn, ProcessedDiagnostics, Profile, Severity,
    SourceRange, SourceSpan, Summary,
};

/// Identity supplied by a framework when it creates reports and rule catalogs.
///
/// Derive `Debug`, `Clone`, `PartialEq` and `Eq` on the marker type to use
/// the corresponding derived implementations on [`DoctorReport`].
pub trait Tool {
    const NAME: &'static str;
    const VERSION: &'static str;
    const DISPLAY_NAME: &'static str;
    const INFORMATION_URI: &'static str;
    const FINGERPRINT_KEY: &'static str;
    const PRUNE_COMMAND: &'static str;
}

/// Stable schema version used by machine-readable output.
pub const OUTPUT_SCHEMA_VERSION: &str = "1";

/// Report mode used by machine-readable output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ReportMode {
    #[default]
    Check,
    Editor,
    IntroducedOnly,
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
pub struct DiffMetadata {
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
pub struct DoctorReport<T> {
    #[serde(skip)]
    marker: PhantomData<T>,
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

impl<T: Tool> DoctorReport<T> {
    #[must_use]
    pub fn new(
        workspace_root: impl Into<Utf8PathBuf>,
        profile: Profile,
        fail_on: FailOn,
        diagnostics: Vec<Diagnostic>,
    ) -> Self {
        let summary = Summary::from_diagnostics(&diagnostics);
        Self::from_processed(
            workspace_root,
            profile,
            fail_on,
            ProcessedDiagnostics {
                diagnostics,
                summary,
            },
        )
    }

    /// Build a report without losing counts from suppression and baseline filtering.
    #[must_use]
    pub fn from_processed(
        workspace_root: impl Into<Utf8PathBuf>,
        profile: Profile,
        fail_on: FailOn,
        processed: ProcessedDiagnostics,
    ) -> Self {
        let ProcessedDiagnostics {
            diagnostics,
            summary,
        } = processed;
        Self {
            marker: PhantomData,
            version: OUTPUT_SCHEMA_VERSION.to_string(),
            tool: ToolInfo::for_tool::<T>(),
            workspace_root: workspace_root.into(),
            profile,
            fail_on,
            summary,
            diagnostics,
            mode: ReportMode::Check,
            diff: None,
        }
    }

    /// Change the reporting tool while retaining the scan mode, diff and filter counts.
    #[must_use]
    pub fn with_tool<U: Tool>(self) -> DoctorReport<U> {
        DoctorReport {
            marker: PhantomData,
            version: self.version,
            tool: ToolInfo::for_tool::<U>(),
            workspace_root: self.workspace_root,
            profile: self.profile,
            fail_on: self.fail_on,
            summary: self.summary,
            diagnostics: self.diagnostics,
            mode: self.mode,
            diff: self.diff,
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

    pub fn mark_introduced_only(&mut self, diff: DiffMetadata) {
        self.mode = ReportMode::IntroducedOnly;
        self.diff = Some(diff);
    }

    pub fn mark_editor(&mut self) {
        self.mode = ReportMode::Editor;
        self.diff = None;
    }

    pub const fn mode(&self) -> ReportMode {
        self.mode
    }

    pub fn diff(&self) -> Option<&DiffMetadata> {
        self.diff.as_ref()
    }
}

/// Tool metadata in JSON output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInfo {
    pub name: String,
    pub version: String,
}

impl ToolInfo {
    fn for_tool<T: Tool>() -> Self {
        Self {
            name: T::NAME.to_string(),
            version: T::VERSION.to_string(),
        }
    }
}

/// Public JSON report contract for `--format json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonReport {
    pub version: String,
    pub mode: JsonScanMode,
    pub tool: JsonTool,
    pub workspace_root: Utf8PathBuf,
    pub profile: Profile,
    pub fail_on: FailOn,
    pub summary: JsonSummary,
    #[serde(default)]
    pub diff: Option<JsonDiffMetadata>,
    pub diagnostics: Vec<JsonDiagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JsonScanMode {
    Check,
    Editor,
    IntroducedOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonTool {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonSummary {
    pub critical: usize,
    pub error: usize,
    pub warn: usize,
    pub info: usize,
    pub suppressed: usize,
    pub baseline_ignored: usize,
    pub baseline_stale: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonDiffMetadata {
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub changed_files: Vec<Utf8PathBuf>,
    #[serde(default)]
    pub changed_ranges: Vec<SourceRange>,
    #[serde(default)]
    pub base_diagnostic_count: usize,
    #[serde(default)]
    pub current_diagnostic_count: usize,
    #[serde(default)]
    pub introduced_diagnostic_count: usize,
    #[serde(default)]
    pub unchanged_diagnostic_count: usize,
    #[serde(default)]
    pub scoped_out_diagnostic_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonDiagnostic {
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

impl<T: Tool> From<&DoctorReport<T>> for JsonReport {
    fn from(report: &DoctorReport<T>) -> Self {
        Self {
            version: OUTPUT_SCHEMA_VERSION.to_string(),
            mode: JsonScanMode::from(report.mode()),
            tool: JsonTool::from(&report.tool),
            workspace_root: report.workspace_root.clone(),
            profile: report.profile,
            fail_on: report.fail_on,
            summary: JsonSummary::from(&report.summary),
            diff: report.diff().map(JsonDiffMetadata::from),
            diagnostics: report
                .diagnostics
                .iter()
                .map(JsonDiagnostic::from)
                .collect(),
        }
    }
}

impl From<ReportMode> for JsonScanMode {
    fn from(mode: ReportMode) -> Self {
        match mode {
            ReportMode::Check => Self::Check,
            ReportMode::Editor => Self::Editor,
            ReportMode::IntroducedOnly => Self::IntroducedOnly,
        }
    }
}

impl From<&ToolInfo> for JsonTool {
    fn from(tool: &ToolInfo) -> Self {
        Self {
            name: tool.name.clone(),
            version: tool.version.clone(),
        }
    }
}

impl From<&Summary> for JsonSummary {
    fn from(summary: &Summary) -> Self {
        Self {
            critical: summary.critical,
            error: summary.error,
            warn: summary.warn,
            info: summary.info,
            suppressed: summary.suppressed,
            baseline_ignored: summary.baseline_ignored,
            baseline_stale: summary.baseline_stale,
        }
    }
}

impl From<&DiffMetadata> for JsonDiffMetadata {
    fn from(diff: &DiffMetadata) -> Self {
        Self {
            base: diff.base.clone(),
            head: diff.head.clone(),
            changed_files: diff.changed_files.clone(),
            changed_ranges: diff.changed_ranges.clone(),
            base_diagnostic_count: diff.base_diagnostic_count,
            current_diagnostic_count: diff.current_diagnostic_count,
            introduced_diagnostic_count: diff.introduced_diagnostic_count,
            unchanged_diagnostic_count: diff.unchanged_diagnostic_count,
            scoped_out_diagnostic_count: diff.scoped_out_diagnostic_count,
        }
    }
}

impl From<&Diagnostic> for JsonDiagnostic {
    fn from(diagnostic: &Diagnostic) -> Self {
        Self {
            id: diagnostic.id.clone(),
            severity: diagnostic.severity,
            confidence: diagnostic.confidence,
            title: diagnostic.title.clone(),
            message: diagnostic.message.clone(),
            category: diagnostic.category,
            package: diagnostic.package.clone(),
            span: diagnostic.span.clone(),
            range: diagnostic.range.clone(),
            evidence: diagnostic.evidence.clone(),
            help: diagnostic.help.clone(),
            docs_url: diagnostic.docs_url.clone(),
            tags: diagnostic.tags.clone(),
            fingerprint: diagnostic.fingerprint.clone(),
            suggested_fix: diagnostic.suggested_fix.clone(),
        }
    }
}
