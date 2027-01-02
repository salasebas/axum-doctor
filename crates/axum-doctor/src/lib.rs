#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod api;
mod framework;
mod route_index;
mod routes;
mod rule;
mod rules;
#[cfg(feature = "unstable-api")]
#[doc(hidden)]
pub mod unstable;

#[doc(hidden)]
pub use framework::Axum;

pub use api::{
    public_api_symbols, run_check, run_cli, run_editor_check, BaselineConfig, Category, Confidence,
    ConfigOrigin, DetectConfig, Diagnostic, DiagnosticBuilder, DoctorConfig, EditorWorkspace,
    Evidence, FailOn, FileOverlay, JsonDiagnostic, JsonDiffMetadata, JsonReport, JsonScanMode,
    JsonSummary, JsonTool, OutputConfig, OutputFormat, PathsConfig, Profile, RuleConfig,
    RuleSeverity, ScanCacheKey, ScanOptions, ScanReport, Severity, SourcePosition, SourceRange,
    SourceSpan, Summary, SuppressionConfig, ToolInfo,
};
pub use web_doctor_engine::{DoctorError, DoctorResult};

/// The current `axum-doctor` package version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Returns the current `axum-doctor` package version.
#[must_use]
pub const fn version() -> &'static str {
    VERSION
}
