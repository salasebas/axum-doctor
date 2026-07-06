use camino::Utf8PathBuf;
use serde::Serialize;

use crate::model::{
    Category, Confidence, Diagnostic, DoctorReport, Evidence, FailOn, Profile, Severity,
    SourceRange, SourceSpan, Summary, ToolInfo, OUTPUT_SCHEMA_VERSION,
};

/// Public JSON report contract for `--format json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JsonReport {
    pub version: String,
    pub mode: JsonScanMode,
    pub tool: JsonTool,
    pub workspace_root: Utf8PathBuf,
    pub profile: Profile,
    pub fail_on: FailOn,
    pub summary: JsonSummary,
    pub diff: Option<JsonDiffMetadata>,
    pub diagnostics: Vec<JsonDiagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum JsonScanMode {
    Check,
    Editor,
    IntroducedOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JsonTool {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JsonSummary {
    pub critical: usize,
    pub error: usize,
    pub warn: usize,
    pub info: usize,
    pub suppressed: usize,
    pub baseline_ignored: usize,
    pub baseline_stale: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JsonDiffMetadata {
    pub base: Option<String>,
    pub head: Option<String>,
    pub changed_files: Vec<Utf8PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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

impl From<&DoctorReport> for JsonReport {
    fn from(report: &DoctorReport) -> Self {
        Self {
            version: OUTPUT_SCHEMA_VERSION.to_string(),
            mode: JsonScanMode::Check,
            tool: JsonTool::from(&report.tool),
            workspace_root: report.workspace_root.clone(),
            profile: report.profile,
            fail_on: report.fail_on,
            summary: JsonSummary::from(&report.summary),
            diff: None,
            diagnostics: report
                .diagnostics
                .iter()
                .map(JsonDiagnostic::from)
                .collect(),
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

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::model::{Diagnostic, OutputFormat};

    #[test]
    fn empty_report_has_stable_shape() -> Result<(), Box<dyn std::error::Error>> {
        let report = DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, Vec::new());
        let value: Value = serde_json::to_value(JsonReport::from(&report))?;

        assert_eq!(value["version"].as_str(), Some("1"));
        assert_eq!(value["mode"].as_str(), Some("check"));
        assert!(value["diff"].is_null());
        assert_eq!(value["workspace_root"].as_str(), Some("/workspace"));
        assert_eq!(value["diagnostics"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["summary"]["error"].as_u64(), Some(0));
        assert_eq!(value["tool"]["name"].as_str(), Some("cargo-axum-doctor"));
        Ok(())
    }

    #[test]
    fn one_diagnostic_has_public_fields() -> Result<(), Box<dyn std::error::Error>> {
        let diagnostic = Diagnostic::builder(
            "AXDTEST",
            "Example diagnostic",
            Category::Project,
            Severity::Warn,
        )
        .confidence(Confidence::Medium)
        .span(SourceSpan::new("src/main.rs", 7, 3))
        .message("Example message")
        .evidence("source", "structured fact")
        .help("Fix the example")
        .tag("project")
        .build();
        let report = DoctorReport::new("/workspace", Profile::Ci, FailOn::Warn, vec![diagnostic]);
        let value: Value = serde_json::to_value(JsonReport::from(&report))?;
        let diagnostics = value["diagnostics"]
            .as_array()
            .ok_or("diagnostics should be an array")?;
        let first = diagnostics.first().ok_or("one diagnostic should exist")?;

        assert_eq!(first["id"].as_str(), Some("AXDTEST"));
        assert_eq!(first["severity"].as_str(), Some("warn"));
        assert_eq!(first["confidence"].as_str(), Some("medium"));
        assert_eq!(first["span"]["file"].as_str(), Some("src/main.rs"));
        assert_eq!(first["range"]["file"].as_str(), Some("src/main.rs"));
        assert_eq!(first["range"]["start"]["line"].as_u64(), Some(7));
        assert_eq!(first["range"]["start"]["column"].as_u64(), Some(3));
        assert_eq!(first["range"]["end"]["line"].as_u64(), Some(7));
        assert_eq!(first["range"]["end"]["column"].as_u64(), Some(4));
        assert_eq!(first["range"]["fact"].as_str(), Some("diagnostic-span"));
        assert_eq!(first["evidence"][0]["kind"].as_str(), Some("source"));
        Ok(())
    }

    #[test]
    fn summary_preserves_filter_counts() -> Result<(), Box<dyn std::error::Error>> {
        let mut report = DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, Vec::new());
        report.summary.suppressed = 2;
        report.summary.baseline_ignored = 3;
        report.summary.baseline_stale = 4;

        let value: Value = serde_json::to_value(JsonReport::from(&report))?;
        assert_eq!(value["summary"]["suppressed"].as_u64(), Some(2));
        assert_eq!(value["summary"]["baseline_ignored"].as_u64(), Some(3));
        assert_eq!(value["summary"]["baseline_stale"].as_u64(), Some(4));
        Ok(())
    }

    #[test]
    fn json_output_does_not_expose_internal_source_text() -> Result<(), Box<dyn std::error::Error>>
    {
        let diagnostic = Diagnostic::builder(
            "AXDTEST",
            "Example diagnostic",
            Category::Project,
            Severity::Info,
        )
        .message("Example message")
        .evidence("fact", "safe evidence")
        .build();
        let report = DoctorReport::new("/workspace", Profile::Dev, FailOn::Off, vec![diagnostic]);
        let text = crate::output::render_report(&report, OutputFormat::Json)?;

        assert!(!text.contains("source_index"));
        assert!(!text.contains("fn main"));
        assert!(text.contains("safe evidence"));
        Ok(())
    }
}
