//! Public library facade for downstream tools.

pub use crate::cli::run_cli;
pub use crate::config::{
    AppType, BaselineConfig, ColorChoice, ConfigOrigin, DetectConfig, DoctorConfig, OutputConfig,
    PathsConfig, ProjectConfig, RuleConfig, RuleSeverity, RuntimeKind, SuppressionConfig,
};
pub use crate::model::{
    Category, Confidence, Diagnostic, DiagnosticBuilder, Evidence, FailOn, FileOverlay,
    OutputFormat, Profile, ScanCacheKey, Severity, SourcePosition, SourceRange, SourceSpan,
    Summary, ToolInfo,
};
pub use crate::report_schema::{
    JsonDiagnostic, JsonDiffMetadata, JsonReport, JsonScanMode, JsonSummary, JsonTool,
};
pub use crate::runner::CheckOptions as ScanOptions;
pub use crate::{version, DoctorError, DoctorResult, VERSION};

/// Report returned by the scanner facade.
pub type ScanReport = crate::model::DoctorReport;

/// Runs the default static scanner and returns the processed report.
pub fn run_check(options: &ScanOptions) -> DoctorResult<ScanReport> {
    crate::runner::run(options)
}

/// Runs the scanner for editor integrations with in-memory file overlays.
///
/// This uses the same scanner, route index, rule registry, and diagnostic
/// pipeline as [`run_check`]. The returned report is marked as editor mode.
pub fn run_editor_check(
    options: &ScanOptions,
    overlays: Vec<FileOverlay>,
) -> DoctorResult<ScanReport> {
    let mut editor_options = options.clone();
    editor_options.overlays = overlays;
    editor_options.introduced_only = false;
    editor_options.base_report = None;
    editor_options.changed_files.clear();
    editor_options.changed_ranges.clear();
    crate::runner::run_editor(&editor_options)
}

/// Stable public symbols that should be reviewed before releases.
const PUBLIC_API_SYMBOLS: &[&str] = &[
    "api",
    "VERSION",
    "version",
    "DoctorResult",
    "DoctorConfig",
    "DoctorError",
    "ScanOptions",
    "ScanReport",
    "public_api_symbols",
    "run_check",
    "run_editor_check",
    "run_cli",
    "FileOverlay",
    "SourceRange",
    "SourcePosition",
    "ScanCacheKey",
    "JsonReport",
    "JsonDiagnostic",
    "JsonDiffMetadata",
    "JsonSummary",
    "JsonTool",
    "JsonScanMode",
    "Diagnostic",
    "Severity",
    "Confidence",
    "Category",
    "Profile",
    "FailOn",
    "OutputFormat",
    "SourceSpan",
    "Evidence",
    "Summary",
    "ToolInfo",
    "DiagnosticBuilder",
    "ProjectConfig",
    "AppType",
    "RuntimeKind",
    "PathsConfig",
    "DetectConfig",
    "OutputConfig",
    "ColorChoice",
    "BaselineConfig",
    "SuppressionConfig",
    "RuleConfig",
    "RuleSeverity",
    "ConfigOrigin",
];

#[must_use]
pub const fn public_api_symbols() -> &'static [&'static str] {
    PUBLIC_API_SYMBOLS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_api_symbol_list_includes_facade_entry_points() {
        let symbols = public_api_symbols();
        assert!(symbols.contains(&"run_check"));
        assert!(symbols.contains(&"run_editor_check"));
        assert!(symbols.contains(&"run_cli"));
        assert!(symbols.contains(&"ScanOptions"));
        assert!(symbols.contains(&"ScanReport"));
        assert!(symbols.contains(&"JsonReport"));
        assert!(symbols.contains(&"DoctorError"));
        assert!(symbols.contains(&"DoctorResult"));
        assert!(symbols.contains(&"VERSION"));
        assert!(symbols.contains(&"version"));
        assert!(symbols.contains(&"public_api_symbols"));
        assert!(!symbols.contains(&"unstable"));
        assert!(!symbols.contains(&"SourceFile"));
        assert!(!symbols.contains(&"SourceIndex"));
        assert!(!symbols.contains(&"build_project_snapshot"));
        assert!(!symbols.contains(&"route_index"));
    }
}
