use std::panic::RefUnwindSafe;

use web_doctor_core::{Diagnostic, RuleSettings};

use crate::catalog::RuleMetadata;
use crate::config::DoctorConfig;
use crate::model::Project;

/// A web framework that an [`Analyzer`](crate::Analyzer) checks.
///
/// Each framework finds its own routes and handlers in the shared [`Project`].
/// Checks that do not depend on a framework run once for the workspace.
pub trait Framework: Sync + RefUnwindSafe {
    /// The display name, such as `Axum`.
    fn name(&self) -> &'static str;

    /// The crate that a package depends on when it uses this framework.
    fn dependency(&self) -> &'static str;

    /// The rules that [`analyze`](Self::analyze) can report. Their IDs share one prefix.
    fn rules(&self) -> &[RuleMetadata];

    /// Runs the rules that `settings` enables.
    fn analyze(
        &self,
        project: &Project,
        config: &DoctorConfig,
        settings: &RuleSettings<'_>,
    ) -> Analysis;

    /// Lists the routes for `inspect routes`, one per line.
    fn describe_routes(
        &self,
        project: &Project,
        config: &DoctorConfig,
        settings: &RuleSettings<'_>,
    ) -> String;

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
