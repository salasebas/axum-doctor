//! Public library facade for downstream tools.

use std::{env, panic, thread};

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

const MIN_SCAN_STACK_SIZE: usize = 16 * 1024 * 1024;

/// Runs the default static scanner and returns the processed report.
///
/// The scan runs on its own thread, so repeated calls do not accumulate parsed
/// source in the calling thread. Its stack is 16 MiB, or `RUST_MIN_STACK` bytes
/// if that is larger. A panic in the scan resumes in the caller. Do not call
/// this from a procedural macro, whose API is bound to its own thread.
///
/// # Errors
///
/// Returns [`DoctorError`] when the scan fails or its thread cannot start.
pub fn run_check(options: &ScanOptions) -> DoctorResult<ScanReport> {
    on_scan_thread(|| crate::runner::run(options))
}

/// Runs the scanner for editor integrations with in-memory file overlays.
///
/// This uses the same scanner, route index, rule registry, and diagnostic
/// pipeline as [`run_check`], also on its own thread. The returned report is
/// marked as editor mode.
///
/// # Errors
///
/// Returns [`DoctorError`] when the scan fails or its thread cannot start.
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
    on_scan_thread(|| crate::runner::run_editor(&editor_options))
}

// proc-macro2 keeps every parsed source in a thread-local map until the thread exits.
fn on_scan_thread(
    scan: impl FnOnce() -> DoctorResult<ScanReport> + Send,
) -> DoctorResult<ScanReport> {
    thread::scope(|scope| {
        thread::Builder::new()
            .name("axum-doctor".to_string())
            .stack_size(scan_stack_size())
            .spawn_scoped(scope, scan)
            .map_err(|source| DoctorError::Internal {
                message: "failed to start the scan thread".to_string(),
                source: Some(source.to_string()),
            })?
            .join()
            .unwrap_or_else(|payload| panic::resume_unwind(payload))
    })
}

// An explicit stack size overrides `RUST_MIN_STACK`, and the 2 MiB default is too small for syn.
fn scan_stack_size() -> usize {
    env::var("RUST_MIN_STACK")
        .ok()
        .and_then(|size| size.parse().ok())
        .map_or(MIN_SCAN_STACK_SIZE, |size: usize| {
            size.max(MIN_SCAN_STACK_SIZE)
        })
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
    fn scan_panic_reaches_the_caller_with_its_payload() {
        let caught =
            panic::catch_unwind(|| on_scan_thread(|| panic::resume_unwind(Box::new("boom"))));

        assert_eq!(
            caught
                .err()
                .and_then(|payload| payload.downcast_ref().copied()),
            Some("boom")
        );
    }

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
