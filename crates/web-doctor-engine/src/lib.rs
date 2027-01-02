#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod baseline;
mod cache;
mod catalog;
pub mod checks;
mod cli;
pub mod config;
mod context;
mod diagnostic_pipeline;
mod error;
pub mod exits;
mod framework;
pub mod functions;
pub mod identifiers;
pub mod model;
mod output;
mod path_filter;
pub mod resolution;
mod runner;
mod scan_thread;
mod shared_rules;
pub mod source_index;
mod workspace;

pub use catalog::{Catalog, RuleExecutionMode, RuleMetadata};
pub use cli::run_cli;
pub use context::AnalysisContext;
pub use diagnostic_pipeline::route_anchor;
pub use error::{DoctorError, DoctorResult};
pub use framework::{route_line, Analysis, Framework};
pub use runner::{Analyzer, CheckOptions, LoadedWorkspace};
