use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::{Confidence, Profile, RuleMetadata, RunsWhen, Severity};

/// Suppression configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuppressionConfig {
    pub require_reason: bool,
    pub show_suppressions: bool,
}

impl Default for SuppressionConfig {
    fn default() -> Self {
        Self {
            require_reason: true,
            show_suppressions: false,
        }
    }
}

/// Per-rule configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(default)]
pub struct RuleConfig {
    pub enabled: Option<bool>,
    pub severity: Option<RuleSeverity>,
    pub confidence: Option<Confidence>,
}

impl<'de> Deserialize<'de> for RuleConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            Short(RuleSeverity),
            Detailed {
                enabled: Option<bool>,
                severity: Option<RuleSeverity>,
                confidence: Option<Confidence>,
            },
        }

        match Input::deserialize(deserializer)? {
            Input::Short(severity) => Ok(Self {
                enabled: Some(severity != RuleSeverity::Off),
                severity: Some(severity),
                confidence: None,
            }),
            Input::Detailed {
                enabled,
                severity,
                confidence,
            } => Ok(Self {
                enabled,
                severity,
                confidence,
            }),
        }
    }
}

/// Rule severity override, including `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSeverity {
    Off,
    Info,
    Warn,
    Error,
    Critical,
}

impl RuleSeverity {
    #[must_use]
    pub const fn severity(self) -> Option<Severity> {
        match self {
            Self::Off => None,
            Self::Info => Some(Severity::Info),
            Self::Warn => Some(Severity::Warn),
            Self::Error => Some(Severity::Error),
            Self::Critical => Some(Severity::Critical),
        }
    }
}

impl RuleConfig {
    #[must_use]
    pub fn severity_or(&self, default: Severity) -> Severity {
        self.severity
            .and_then(RuleSeverity::severity)
            .unwrap_or(default)
    }

    #[must_use]
    pub fn confidence_or(&self, default: Confidence) -> Confidence {
        self.confidence.unwrap_or(default)
    }

    fn enabled_override(&self) -> Option<bool> {
        if self.enabled == Some(false) || self.severity == Some(RuleSeverity::Off) {
            Some(false)
        } else if self.severity.is_some() || self.confidence.is_some() {
            Some(true)
        } else {
            self.enabled
        }
    }
}

/// Rule overrides resolved against the catalog and the profile.
#[derive(Debug, Clone)]
pub struct RuleSettings<'a> {
    overrides: &'a BTreeMap<String, RuleConfig>,
    runs_when: BTreeMap<&'static str, RunsWhen>,
    profile: Profile,
}

impl<'a> RuleSettings<'a> {
    #[must_use]
    pub fn new<M>(
        catalog: &[RuleMetadata<M>],
        overrides: &'a BTreeMap<String, RuleConfig>,
    ) -> Self {
        Self {
            overrides,
            runs_when: catalog
                .iter()
                .map(|rule| (rule.id, rule.runs_when))
                .collect(),
            profile: Profile::default(),
        }
    }

    #[must_use]
    pub fn with_profile(mut self, profile: Profile) -> Self {
        self.profile = profile;
        self
    }

    /// Reports whether a rule runs. An override wins over the profile.
    /// IDs missing from the catalog always run.
    #[must_use]
    pub fn is_enabled(&self, rule_id: &str) -> bool {
        self.overrides
            .get(rule_id)
            .and_then(RuleConfig::enabled_override)
            .unwrap_or_else(|| {
                self.runs_when
                    .get(rule_id)
                    .is_none_or(|runs_when| runs_when.includes(self.profile))
            })
    }

    pub(crate) fn get(&self, rule_id: &str) -> Option<&'a RuleConfig> {
        self.overrides.get(rule_id)
    }
}
