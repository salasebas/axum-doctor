#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod api;
mod baseline;
mod cache;
mod cli;
mod config;
mod diagnostic_pipeline;
mod identifiers;
mod model;
mod output;
mod report_schema;
mod route_index;
mod rule;
mod rules;
mod source_index;
mod workspace;

mod path_filter;
mod runner;

use std::fmt::{self, Display, Formatter};

#[doc(hidden)]
pub use cli::run_cli_for;

pub use api::{
    public_api_symbols, run_check, run_cli, run_editor_check, AppType, BaselineConfig, Category,
    ColorChoice, Confidence, ConfigOrigin, DetectConfig, Diagnostic, DiagnosticBuilder,
    DoctorConfig, EditorWorkspace, Evidence, FailOn, FileOverlay, JsonDiagnostic, JsonDiffMetadata,
    JsonReport, JsonScanMode, JsonSummary, JsonTool, OutputConfig, OutputFormat, PathsConfig,
    Profile, ProjectConfig, RuleConfig, RuleSeverity, RuntimeKind, ScanCacheKey, ScanOptions,
    ScanReport, Severity, SourcePosition, SourceRange, SourceSpan, Summary, SuppressionConfig,
    ToolInfo,
};

/// Unstable implementation details exposed for temporary tooling and tests.
///
/// These symbols are not part of the stable facade and may change before
/// `0.1.0` without a compatibility guarantee. They are available only when the
/// non-default `unstable-api` feature is enabled.
#[cfg(feature = "unstable-api")]
#[doc(hidden)]
pub mod unstable {
    pub use crate::model::{
        HttpMethod, ModuleKind, ProjectSnapshot, RouteInfo, UnresolvedRouteReferenceKind,
    };
    pub use crate::output::render_report;
    pub use crate::route_index::canonicalize_route;
    pub use crate::runner::build_project_snapshot;
}

/// The current `axum-doctor` package version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Returns the current `axum-doctor` package version.
#[must_use]
pub const fn version() -> &'static str {
    VERSION
}

/// Result type used by the crate.
pub type DoctorResult<T> = Result<T, DoctorError>;

/// Top-level error type for CLI and library callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoctorError {
    Cli {
        message: String,
    },
    Config {
        message: String,
        source: Option<String>,
    },
    Discovery {
        message: String,
        source: Option<String>,
    },
    Io {
        message: String,
        source: String,
    },
    Internal {
        message: String,
        source: Option<String>,
    },
}

impl DoctorError {
    /// Stable process exit code for this error class.
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Cli { .. } | Self::Config { .. } => 2,
            Self::Discovery { .. } => 3,
            Self::Io { .. } | Self::Internal { .. } => 4,
        }
    }
}

impl Display for DoctorError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cli { message } => write!(formatter, "{message}"),
            Self::Config { message, source }
            | Self::Discovery { message, source }
            | Self::Internal { message, source } => {
                if let Some(source) = source {
                    write!(formatter, "{message}: {source}")
                } else {
                    write!(formatter, "{message}")
                }
            }
            Self::Io { message, source } => write!(formatter, "{message}: {source}"),
        }
    }
}

impl std::error::Error for DoctorError {}
