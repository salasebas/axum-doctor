use std::collections::BTreeMap;

use crate::{
    Category, Confidence, Diagnostic, DiagnosticBuilder, Profile, RuleConfig, RuleSettings,
    Severity,
};

/// Documentation location for a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleDocs {
    /// Built-in rule documentation at `docs/rules/<RULE_ID>.md`.
    BuiltIn,
    /// Local repository path, relative to the crate root.
    LocalPath(&'static str),
    /// External documentation URL.
    ExternalUrl(&'static str),
    /// Documentation is intentionally absent for the stated reason.
    Missing { reason: &'static str },
}

impl RuleDocs {
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::BuiltIn | Self::LocalPath(_) => "local",
            Self::ExternalUrl(_) => "url",
            Self::Missing { .. } => "missing",
        }
    }
}

/// When a rule runs if the user has not configured it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunsWhen {
    /// In every profile.
    Always,
    /// In every profile except `dev`.
    BeforeRelease,
    /// Only when the user configures the rule.
    OptIn,
}

impl RunsWhen {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::BeforeRelease => "before-release",
            Self::OptIn => "opt-in",
        }
    }

    #[must_use]
    pub const fn includes(self, profile: Profile) -> bool {
        match self {
            Self::Always => true,
            Self::BeforeRelease => !matches!(profile, Profile::Dev),
            Self::OptIn => false,
        }
    }
}

/// Rule metadata shown by `rules` and `explain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMetadata<M> {
    pub id: &'static str,
    pub title: &'static str,
    pub category: Category,
    pub default_severity: Severity,
    pub default_confidence: Confidence,
    pub runs_when: RunsWhen,
    pub tags: &'static [&'static str],
    pub execution_mode: M,
    pub docs: RuleDocs,
    pub explanation: &'static str,
    pub remediation: &'static str,
    docs_repository_root: &'static str,
}

/// Rule properties shared by executable checks and catalog-only diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleMetadataSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub category: Category,
    pub severity: Severity,
    pub confidence: Confidence,
    pub tags: &'static [&'static str],
    pub explanation: &'static str,
    pub remediation: &'static str,
}

impl<M> RuleMetadata<M> {
    /// Resolves built-in documentation against the supplied repository URL.
    #[must_use]
    pub const fn built_in(
        spec: RuleMetadataSpec,
        execution_mode: M,
        docs_repository_root: &'static str,
    ) -> Self {
        Self {
            id: spec.id,
            title: spec.title,
            category: spec.category,
            default_severity: spec.severity,
            default_confidence: spec.confidence,
            runs_when: RunsWhen::Always,
            tags: spec.tags,
            execution_mode,
            docs: RuleDocs::BuiltIn,
            docs_repository_root,
            explanation: spec.explanation,
            remediation: spec.remediation,
        }
    }

    /// Reports whether the rule runs with the default profile and no configuration.
    #[must_use]
    pub fn enabled_by_default(&self) -> bool {
        self.runs_when.includes(Profile::default())
    }

    /// Returns the public documentation URL for this rule when available.
    #[must_use]
    pub fn docs_url(&self) -> Option<String> {
        let root = self.docs_repository_root;
        match self.docs {
            RuleDocs::BuiltIn => Some(format!("{root}/docs/rules/{}.md", self.id)),
            RuleDocs::LocalPath(path) => Some(format!("{root}/{path}")),
            RuleDocs::ExternalUrl(url) => Some(url.to_string()),
            RuleDocs::Missing { .. } => None,
        }
    }

    /// Returns the reason documentation is intentionally absent, if any.
    #[must_use]
    pub const fn docs_missing_reason(&self) -> Option<&'static str> {
        match self.docs {
            RuleDocs::Missing { reason } => Some(reason),
            RuleDocs::BuiltIn | RuleDocs::LocalPath(_) | RuleDocs::ExternalUrl(_) => None,
        }
    }

    /// Returns the repository-relative path for local documentation.
    #[must_use]
    pub fn required_docs_path(&self) -> Option<String> {
        match self.docs {
            RuleDocs::BuiltIn => Some(format!("docs/rules/{}.md", self.id)),
            RuleDocs::LocalPath(path) => Some(path.to_string()),
            RuleDocs::ExternalUrl(_) | RuleDocs::Missing { .. } => None,
        }
    }

    /// Creates a diagnostic builder populated from rule metadata.
    #[must_use]
    pub fn diagnostic_builder(&self) -> DiagnosticBuilder {
        let mut builder =
            Diagnostic::builder(self.id, self.title, self.category, self.default_severity)
                .confidence(self.default_confidence)
                .tag(self.category.as_str());

        if let Some(docs_url) = self.docs_url() {
            builder = builder.docs_url(docs_url);
        }
        for tag in self.tags {
            if *tag != self.category.as_str() {
                builder = builder.tag(*tag);
            }
        }
        builder
    }
}

/// Project data and configuration borrowed for one analysis.
#[derive(Debug)]
pub struct RuleContext<'a, P, C> {
    pub project: &'a P,
    pub config: &'a C,
}

impl<P, C> Copy for RuleContext<'_, P, C> {}

impl<P, C> Clone for RuleContext<'_, P, C> {
    fn clone(&self) -> Self {
        *self
    }
}

/// A framework's check for a single rule.
pub type RuleCheck<P, C, M> = fn(&RuleContext<'_, P, C>, &RuleMetadata<M>) -> Vec<Diagnostic>;

/// An executable rule and the analysis mode its check requires.
#[derive(Debug, Clone)]
pub struct RuleDefinition<P, C, M> {
    pub metadata: RuleMetadata<M>,
    pub check: RuleCheck<P, C, M>,
}

impl<P, C, M> RuleDefinition<P, C, M> {
    #[must_use]
    pub fn new(metadata: RuleMetadata<M>, check: RuleCheck<P, C, M>) -> Self {
        Self { metadata, check }
    }

    /// The registry skips this check unless the user configures it.
    #[must_use]
    pub fn opt_in(self) -> Self {
        self.runs_when(RunsWhen::OptIn)
    }

    /// The registry skips this check in the `dev` profile.
    #[must_use]
    pub fn before_release(self) -> Self {
        self.runs_when(RunsWhen::BeforeRelease)
    }

    fn runs_when(mut self, runs_when: RunsWhen) -> Self {
        self.metadata.runs_when = runs_when;
        self
    }

    #[must_use]
    pub fn run(&self, context: &RuleContext<'_, P, C>) -> Vec<Diagnostic> {
        (self.check)(context, &self.metadata)
    }
}

/// Lists all diagnostics in registration order and runs only executable checks.
#[derive(Debug, Clone)]
pub struct RuleRegistry<P, C, M> {
    executable_rules: Vec<RuleDefinition<P, C, M>>,
    catalog: Vec<RuleMetadata<M>>,
}

impl<P, C, M> Default for RuleRegistry<P, C, M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P, C, M: Clone> Extend<RuleDefinition<P, C, M>> for RuleRegistry<P, C, M> {
    fn extend<I: IntoIterator<Item = RuleDefinition<P, C, M>>>(&mut self, rules: I) {
        for rule in rules {
            self.catalog.push(rule.metadata.clone());
            self.executable_rules.push(rule);
        }
    }
}

impl<P, C, M> RuleRegistry<P, C, M> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            executable_rules: Vec::new(),
            catalog: Vec::new(),
        }
    }

    /// Lists diagnostics produced outside the registry without scheduling checks.
    pub fn extend_catalog_only(&mut self, entries: impl IntoIterator<Item = RuleMetadata<M>>) {
        self.catalog.extend(entries);
    }

    #[must_use]
    pub fn rules(&self) -> &[RuleMetadata<M>] {
        &self.catalog
    }

    #[must_use]
    pub fn executable_rules(&self) -> &[RuleDefinition<P, C, M>] {
        &self.executable_rules
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&RuleMetadata<M>> {
        self.catalog.iter().find(|entry| entry.id == id)
    }

    /// Resolve overrides against this registry's catalog after registering all rules.
    ///
    /// The result uses the default profile. Change it with [`RuleSettings::with_profile`].
    #[must_use]
    pub fn settings<'a>(&self, overrides: &'a BTreeMap<String, RuleConfig>) -> RuleSettings<'a> {
        RuleSettings::new(self.rules(), overrides)
    }

    /// Run the checks selected by this registry's [settings](Self::settings).
    #[must_use]
    pub fn run(
        &self,
        context: &RuleContext<'_, P, C>,
        settings: &RuleSettings<'_>,
    ) -> Vec<Diagnostic> {
        self.executable_rules()
            .iter()
            .filter(|rule| settings.is_enabled(rule.metadata.id))
            .flat_map(|rule| rule.run(context))
            .collect()
    }
}
