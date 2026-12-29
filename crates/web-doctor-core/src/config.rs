use serde::{Deserialize, Deserializer, Serialize};

use crate::{Confidence, Severity};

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

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(true) && self.severity != Some(RuleSeverity::Off)
    }
}
