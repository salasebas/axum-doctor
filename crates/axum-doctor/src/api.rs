//! Public library facade for downstream tools.

use std::{env, panic, thread};

use crate::runner::LoadedWorkspace;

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
    let options = editor_options(options, overlays);
    on_scan_thread(|| crate::runner::run_editor(&options))
}

/// A workspace loaded once for repeated editor checks.
///
/// [`EditorWorkspace::load`] asks Cargo for the workspace and reads the
/// configuration. [`EditorWorkspace::check`] reuses both and starts no Cargo
/// process, so it costs only the scan.
///
/// Each check reads the Rust sources, the ignore files, the workspace
/// `Dockerfile` and the baseline again.
///
/// A loaded workspace never refreshes itself. Load a new one after a change to:
///
/// - a `Cargo.toml`, `Cargo.lock` or Cargo configuration file,
/// - the doctor configuration file or the [`ScanOptions`],
/// - the target files that Cargo discovers, such as a new `src/bin/admin.rs`,
/// - the environment, such as `AXUM_DOCTOR_PROFILE` or the Rust toolchain.
///
/// Until then, checks report on the workspace as it was loaded. Use
/// [`run_editor_check`] when you cannot observe those changes.
///
/// # Examples
///
/// ```no_run
/// use axum_doctor::{EditorWorkspace, FileOverlay, ScanOptions};
///
/// # fn main() -> axum_doctor::DoctorResult<()> {
/// let options = ScanOptions::default();
/// let mut workspace = EditorWorkspace::load(&options)?;
/// let edited = FileOverlay::new("src/main.rs", "fn main() {}", "2");
/// let report = workspace.check(vec![edited])?;
///
/// // After `Cargo.toml` changes:
/// workspace = EditorWorkspace::load(&options)?;
/// # let _ = (report, workspace);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct EditorWorkspace {
    loaded: LoadedWorkspace,
}

impl EditorWorkspace {
    /// Resolves the workspace and its configuration.
    ///
    /// This ignores the same options as [`run_editor_check`]: `overlays` and
    /// those for introduced-only filtering. With `locked`, Cargo verifies
    /// `Cargo.lock` here. Later checks do not verify it again. Like
    /// [`run_check`], this runs on its own thread.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] when Cargo rejects the workspace or its lockfile,
    /// when the configuration is invalid or when the thread cannot start.
    pub fn load(options: &ScanOptions) -> DoctorResult<Self> {
        let options = editor_options(options, Vec::new());
        on_scan_thread(|| LoadedWorkspace::load(options)).map(|loaded| Self { loaded })
    }

    /// Scans the current sources with in-memory file overlays.
    ///
    /// While the loaded inputs are current, the report equals the one from
    /// [`run_editor_check`]. Overlays apply only to this check. The scan runs on
    /// its own thread, as in [`run_check`].
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] when the scan fails, the baseline cannot be read
    /// or the scan thread cannot start. The workspace stays usable.
    pub fn check(&self, overlays: Vec<FileOverlay>) -> DoctorResult<ScanReport> {
        on_scan_thread(|| self.loaded.run_editor(&overlays))
    }
}

fn editor_options(options: &ScanOptions, overlays: Vec<FileOverlay>) -> ScanOptions {
    ScanOptions {
        overlays,
        introduced_only: false,
        base_report: None,
        changed_files: Vec::new(),
        changed_ranges: Vec::new(),
        ..options.clone()
    }
}

// proc-macro2 keeps every parsed source in a thread-local map until the thread exits.
fn on_scan_thread<T: Send>(scan: impl FnOnce() -> DoctorResult<T> + Send) -> DoctorResult<T> {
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
    "EditorWorkspace",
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
        let caught = panic::catch_unwind(|| {
            on_scan_thread::<ScanReport>(|| panic::resume_unwind(Box::new("boom")))
        });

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
        assert!(symbols.contains(&"EditorWorkspace"));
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
