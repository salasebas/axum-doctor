use crate::config::DoctorConfig;
use crate::model::{Category, Confidence, Diagnostic, ProjectSnapshot, Severity};

/// Rule metadata shown by `rules` and `explain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMetadata {
    pub id: &'static str,
    pub title: &'static str,
    pub category: Category,
    pub default_severity: Severity,
    pub default_confidence: Confidence,
    pub tags: &'static [&'static str],
    pub docs: &'static str,
}

/// Context passed to rule checks.
#[derive(Debug, Clone, Copy)]
pub struct RuleContext<'a> {
    pub project: &'a ProjectSnapshot,
    pub config: &'a DoctorConfig,
}

/// A built-in rule definition.
#[derive(Debug, Clone)]
pub struct RuleDefinition {
    pub metadata: RuleMetadata,
    pub check: fn(&RuleContext<'_>, &RuleMetadata) -> Vec<Diagnostic>,
}

impl RuleDefinition {
    #[must_use]
    pub fn run(&self, context: &RuleContext<'_>) -> Vec<Diagnostic> {
        (self.check)(context, &self.metadata)
    }
}

/// Registry of built-in rules.
#[derive(Debug, Clone, Default)]
pub struct RuleRegistry {
    rules: Vec<RuleDefinition>,
}

impl RuleRegistry {
    #[must_use]
    pub fn new(rules: Vec<RuleDefinition>) -> Self {
        Self { rules }
    }

    #[must_use]
    pub fn rules(&self) -> &[RuleDefinition] {
        &self.rules
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&RuleDefinition> {
        self.rules.iter().find(|rule| rule.metadata.id == id)
    }

    #[must_use]
    pub fn run(&self, context: &RuleContext<'_>) -> Vec<Diagnostic> {
        self.rules
            .iter()
            .flat_map(|rule| rule.run(context))
            .collect()
    }
}

/// Helper for declaring static rule metadata.
#[must_use]
pub const fn metadata(
    id: &'static str,
    title: &'static str,
    category: Category,
    default_severity: Severity,
    default_confidence: Confidence,
    tags: &'static [&'static str],
    docs: &'static str,
) -> RuleMetadata {
    RuleMetadata {
        id,
        title,
        category,
        default_severity,
        default_confidence,
        tags,
        docs,
    }
}
