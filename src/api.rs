//! Public library facade for downstream tools.

pub use crate::config::DoctorConfig;
pub use crate::model::{
    Category, Confidence, Diagnostic, Evidence, FailOn, FileOverlay, OutputFormat, Profile,
    ScanCacheKey, Severity, SourcePosition, SourceRange, SourceSpan, Summary,
};
pub use crate::report_schema::{
    JsonDiagnostic, JsonDiffMetadata, JsonReport, JsonScanMode, JsonSummary, JsonTool,
};
pub use crate::runner::CheckOptions as ScanOptions;
pub use crate::DoctorError;

use crate::DoctorResult;

/// Report returned by the scanner facade.
pub type ScanReport = crate::model::DoctorReport;

/// Runs the default static scanner and returns the processed report.
pub fn run_check(options: &ScanOptions) -> DoctorResult<ScanReport> {
    crate::runner::run(options)
}

/// Stable public symbols that should be reviewed before releases.
pub const PUBLIC_API_SYMBOLS: &[&str] = &[
    "DoctorConfig",
    "DoctorError",
    "ScanOptions",
    "ScanReport",
    "run_check",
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
        assert!(symbols.contains(&"ScanOptions"));
        assert!(symbols.contains(&"ScanReport"));
        assert!(symbols.contains(&"JsonReport"));
        assert!(symbols.contains(&"DoctorError"));
    }
}
