use std::panic::RefUnwindSafe;

use web_doctor_core::{Diagnostic, SourceSpan};

use crate::catalog::RuleMetadata;
use crate::context::AnalysisContext;

/// A web framework that an [`Analyzer`](crate::Analyzer) checks.
///
/// Each framework finds its own routes and handlers in the
/// [`Project`](crate::model::Project) they share.
/// Checks that do not depend on a framework run once for the workspace.
pub trait Framework: Sync + RefUnwindSafe {
    /// The display name, such as `Axum`.
    fn name(&self) -> &'static str;

    /// The crate that a package depends on when it uses this framework.
    fn dependency(&self) -> &'static str;

    /// The rules that [`analyze`](Self::analyze) can report. Their IDs share one prefix.
    fn rules(&self) -> &[RuleMetadata];

    /// Runs the rules that the settings of `context` enable.
    fn analyze(&self, context: AnalysisContext<'_>) -> Analysis;

    /// Lists the routes for `inspect routes`, one per line.
    fn describe_routes(&self, context: AnalysisContext<'_>) -> String;

    /// The title that fingerprints use for a rule whose title has changed.
    fn fingerprint_title(&self, _rule_id: &str) -> Option<&'static str> {
        None
    }

    /// The symbols that `inspect public-api` lists.
    fn public_api(&self) -> &'static [&'static str] {
        &[]
    }
}

/// What a [`Framework`] found in a project.
#[derive(Debug, Default)]
pub struct Analysis {
    /// Findings before severities, suppressions and baselines apply.
    pub diagnostics: Vec<Diagnostic>,
    pub routes: usize,
}

/// Formats one line of [`Framework::describe_routes`].
///
/// `kind` is a method or a word such as `FALLBACK`, and `details` holds `name=value` pairs.
#[must_use]
pub fn route_line(
    kind: &str,
    path: &str,
    handler: &str,
    details: &str,
    source: &SourceSpan,
) -> String {
    format!(
        "{kind:<7} {path:<32} {handler:<24} {details} source={}:{}\n",
        source.file, source.line
    )
}
