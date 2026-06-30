#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod baseline;
pub mod cli;
pub mod config;
mod diagnostic_pipeline;
pub mod model;
pub mod output;
pub mod report_schema;
pub mod route_index;
pub mod rule;
pub mod rules;
pub mod source_index;
pub mod workspace;

mod path_filter;
mod runner;

use std::fmt::{self, Display, Formatter};

pub use model::{
    Baseline, BaselineItem, Category, Confidence, DependencyIndex, Diagnostic, DoctorReport,
    Evidence, FailOn, FunctionInfo, HttpMethod, OutputFormat, PackageInfo, Profile,
    ProjectSnapshot, RouteIndex, RouteInfo, Severity, SourceFile, SourceIndex, SourceSpan, Summary,
    Suppression, WorkspaceInfo,
};
pub use report_schema::{JsonDiagnostic, JsonReport, JsonScanMode, JsonSummary, JsonTool};
pub use runner::{build_project_snapshot, run, CheckOptions};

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
