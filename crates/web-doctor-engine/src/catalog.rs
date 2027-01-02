use std::fmt;

use web_doctor_core::RuleSettings;

use crate::config::DoctorConfig;
use crate::framework::Framework;

pub type RuleMetadata = web_doctor_core::RuleMetadata<RuleExecutionMode>;

/// Static fact layer a rule is expected to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleExecutionMode {
    Workspace,
    DiagnosticPipeline,
    SourceFileScan,
    RouteIndex,
    RouteTree,
    HandlerBody,
}

impl fmt::Display for RuleExecutionMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl RuleExecutionMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::DiagnosticPipeline => "diagnostic-pipeline",
            Self::SourceFileScan => "source-file-scan",
            Self::RouteIndex => "route-index",
            Self::RouteTree => "route-tree",
            Self::HandlerBody => "handler-body",
        }
    }
}

/// Every rule that one command can report, grouped by category.
#[derive(Debug)]
pub struct Catalog {
    rules: Vec<RuleMetadata>,
}

impl Catalog {
    pub(crate) fn new(
        frameworks: &[&'static dyn Framework],
        shared: impl IntoIterator<Item = RuleMetadata>,
    ) -> Self {
        let mut rules = frameworks
            .iter()
            .flat_map(|framework| framework.rules().iter().cloned())
            .collect::<Vec<_>>();
        rules.extend(shared);
        rules.sort_by_key(|rule| rule.category as usize);
        Self { rules }
    }

    #[must_use]
    pub fn rules(&self) -> &[RuleMetadata] {
        &self.rules
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&RuleMetadata> {
        self.rules.iter().find(|rule| rule.id == id)
    }

    /// Resolves the overrides and the profile of `config`.
    #[must_use]
    pub fn settings<'a>(&self, config: &'a DoctorConfig) -> RuleSettings<'a> {
        RuleSettings::new(&self.rules, &config.rules).with_profile(config.profile)
    }
}
