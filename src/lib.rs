#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod api;
#[doc(hidden)]
pub mod baseline;
mod cache;
#[doc(hidden)]
pub mod cli;
#[doc(hidden)]
pub mod config;
mod diagnostic_pipeline;
#[doc(hidden)]
pub mod model;
#[doc(hidden)]
pub mod output;
pub mod report_schema;
#[doc(hidden)]
pub mod route_index;
#[doc(hidden)]
pub mod rule;
#[doc(hidden)]
pub mod rules;
#[doc(hidden)]
pub mod source_index;
#[doc(hidden)]
pub mod workspace;

mod path_filter;
mod runner;

use std::fmt::{self, Display, Formatter};

pub use api::{public_api_symbols, run_check, ScanOptions, ScanReport};
pub use model::{
    Baseline, BaselineItem, Category, Confidence, DependencyIndex, Diagnostic, DoctorReport,
    Evidence, FailOn, FileCacheKey, FileOverlay, FunctionInfo, HttpMethod, ModuleDeclaration,
    ModuleKind, OutputFormat, PackageInfo, Profile, ProjectSnapshot, RouteIndex, RouteInfo,
    ScanCacheKey, Severity, SourceFile, SourceIndex, SourcePosition, SourceRange, SourceSpan,
    Summary, Suppression, UseImport, WorkspaceInfo,
};
pub use report_schema::{
    JsonDiagnostic, JsonDiffMetadata, JsonReport, JsonScanMode, JsonSummary, JsonTool,
};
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
