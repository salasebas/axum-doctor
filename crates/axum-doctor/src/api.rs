//! Public library facade for downstream tools.

mod config;

use std::process::ExitCode;
use std::sync::LazyLock;

use web_doctor_engine::{Analyzer, LoadedWorkspace};

use crate::framework::Axum;

pub use self::config::DoctorConfig;
pub use crate::{version, VERSION};
pub use web_doctor_core::{
    Category, Confidence, Diagnostic, DiagnosticBuilder, Evidence, FailOn, JsonDiagnostic,
    JsonDiffMetadata, JsonReport, JsonScanMode, JsonSummary, JsonTool, OutputConfig, OutputFormat,
    Profile, RuleConfig, RuleSeverity, Severity, SourcePosition, SourceRange, SourceSpan, Summary,
    SuppressionConfig, ToolInfo,
};
pub use web_doctor_engine::config::{BaselineConfig, ConfigOrigin, DetectConfig, PathsConfig};
pub use web_doctor_engine::model::{FileOverlay, ScanCacheKey};
pub use web_doctor_engine::{CheckOptions as ScanOptions, DoctorError, DoctorResult};

/// Report returned by the scanner facade.
pub type ScanReport = web_doctor_core::DoctorReport<AxumDoctor>;

/// Identifies `cargo axum-doctor` in reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxumDoctor;

impl web_doctor_core::Tool for AxumDoctor {
    const NAME: &'static str = "cargo-axum-doctor";
    const VERSION: &'static str = VERSION;
    const DISPLAY_NAME: &'static str = "axum-doctor";
    const INFORMATION_URI: &'static str = env!("CARGO_PKG_REPOSITORY");
    const FINGERPRINT_KEY: &'static str = "axumDoctorFingerprint";
    const PRUNE_COMMAND: &'static str = "cargo axum-doctor baseline --prune";
}

pub(crate) fn analyzer() -> &'static Analyzer {
    static ANALYZER: LazyLock<Analyzer> = LazyLock::new(|| Analyzer::new(&[&Axum]));
    &ANALYZER
}

/// Run the CLI and return a process exit code.
pub fn run_cli() -> ExitCode {
    web_doctor_engine::run_cli::<AxumDoctor>(&[&Axum])
}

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
    analyzer().check(options)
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
    analyzer().check_for_editor(&editor_options(options, overlays))
}

/// A workspace loaded once for repeated editor checks.
///
/// [`EditorWorkspace::load`] asks Cargo for the workspace and reads the
/// configuration. [`EditorWorkspace::check`] reuses both and starts no Cargo
/// process, so it costs only the scan.
///
/// Each check reads the Rust sources, the ignore files and the baseline again.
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
    loaded: LoadedWorkspace<'static>,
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
        LoadedWorkspace::load(analyzer(), options).map(|loaded| Self { loaded })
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
        self.loaded.check(&overlays)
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
    "PathsConfig",
    "DetectConfig",
    "OutputConfig",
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

    #[test]
    fn empty_report_has_stable_shape() -> Result<(), Box<dyn std::error::Error>> {
        let report = ScanReport::new("/workspace", Profile::Prod, FailOn::Error, Vec::new());
        let value: serde_json::Value = serde_json::to_value(JsonReport::from(&report))?;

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
        let report = ScanReport::new("/workspace", Profile::Dev, FailOn::Off, vec![diagnostic]);
        let text = web_doctor_core::render_json(&report)?;

        assert!(!text.contains("source_index"));
        assert!(!text.contains("fn main"));
        assert!(text.contains("safe evidence"));
        Ok(())
    }

    #[test]
    fn default_config_resolves_rules_against_the_axum_catalog() {
        let config = DoctorConfig::default();
        assert!(config.rule_enabled("AXD2003"));
        assert!(!config.rule_enabled("AXD9001"));
    }
}
