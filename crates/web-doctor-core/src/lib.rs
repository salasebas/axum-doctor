//! Shared diagnostics for Rust web framework analyzers.
//!
//! Register checks against your own project facts and config with [`RuleRegistry`].
//! [`RuleSettings`] combines user overrides with [when each rule runs](RunsWhen).
//! [`DiagnosticPolicy::process`] combines the findings with your fingerprint and
//! suppression policies. [`DoctorReport::from_processed`] preserves filter counts.
//! Implement [`Tool`] to identify your analyzer in text, JSON and SARIF output.
#![forbid(unsafe_code)]

mod baseline;
mod config;
mod diagnostic;
mod diff;
mod output;
mod pipeline;
mod report;
mod rule;

#[cfg(feature = "rust-rules")]
pub mod rust_rules;

pub use baseline::{Baseline, BaselineItem};
pub use config::{RuleConfig, RuleSettings, RuleSeverity, SuppressionConfig};
pub use diagnostic::{
    Category, Confidence, Diagnostic, DiagnosticBuilder, Evidence, FailOn, OutputFormat, Profile,
    Severity, SourcePosition, SourceRange, SourceSpan, Summary,
};
pub use diff::{apply_introduced_only, IntroducedOnlyComparison};
pub use output::{
    render_github_annotations, render_human, render_json, render_rule_catalog_json,
    render_rule_catalog_sarif, render_rule_json, render_sarif, OutputConfig, RenderOptions,
    VerboseMetrics,
};
pub use pipeline::{DiagnosticPolicy, ProcessedDiagnostics, Suppression};
pub use report::{
    DiffMetadata, DoctorReport, JsonDiagnostic, JsonDiffMetadata, JsonReport, JsonScanMode,
    JsonSummary, JsonTool, ReportMode, RunStats, Tool, ToolInfo, OUTPUT_SCHEMA_VERSION,
};
pub use rule::{
    RuleCheck, RuleContext, RuleDefinition, RuleDocs, RuleMetadata, RuleMetadataSpec, RuleRegistry,
    RunsWhen,
};
