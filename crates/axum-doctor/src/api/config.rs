use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};
use web_doctor_core::RuleSettings;
use web_doctor_engine::config;

use super::{
    analyzer, BaselineConfig, Confidence, ConfigOrigin, DetectConfig, DoctorResult, FailOn,
    OutputConfig, OutputFormat, PathsConfig, Profile, RuleConfig, Severity, SuppressionConfig,
};

/// User configuration for a doctor run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DoctorConfig {
    pub version: u8,
    #[serde(skip)]
    pub origin: ConfigOrigin,
    pub profile: Profile,
    pub fail_on: FailOn,
    pub respect_gitignore: bool,
    pub include_low_confidence: bool,
    pub max_warnings: Option<usize>,
    pub paths: PathsConfig,
    pub detect: DetectConfig,
    pub output: OutputConfig,
    pub baseline: BaselineConfig,
    pub suppression: SuppressionConfig,
    pub rules: BTreeMap<String, RuleConfig>,
}

impl Default for DoctorConfig {
    fn default() -> Self {
        config::DoctorConfig::default().into()
    }
}

impl From<config::DoctorConfig> for DoctorConfig {
    fn from(loaded: config::DoctorConfig) -> Self {
        let config::DoctorConfig {
            version,
            origin,
            profile,
            fail_on,
            respect_gitignore,
            include_low_confidence,
            max_warnings,
            paths,
            detect,
            output,
            baseline,
            suppression,
            rules,
        } = loaded;
        Self {
            version,
            origin,
            profile,
            fail_on,
            respect_gitignore,
            include_low_confidence,
            max_warnings,
            paths,
            detect,
            output,
            baseline,
            suppression,
            rules,
        }
    }
}

impl DoctorConfig {
    /// Loads config from defaults plus the first matching config file.
    pub fn load(
        workspace_root: &Utf8Path,
        explicit_config: Option<&Utf8Path>,
        profile: Option<Profile>,
        format: Option<OutputFormat>,
    ) -> DoctorResult<Self> {
        let catalog = analyzer().catalog();
        config::DoctorConfig::load(catalog, workspace_root, explicit_config, profile, format)
            .map(Self::from)
    }

    /// Resolves a path declared by the loaded config file.
    ///
    /// Relative paths are resolved from the config directory, or from the
    /// workspace root when no config file was loaded.
    #[must_use]
    pub fn resolve_config_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        self.origin.config_dir.join(path)
    }

    /// Resolves a workspace-scoped path.
    ///
    /// Relative paths are resolved from the workspace root tracked when config
    /// was loaded.
    #[must_use]
    pub fn resolve_workspace_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        self.origin.workspace_root.join(path)
    }

    /// Resolves a path supplied directly on the CLI.
    ///
    /// Relative CLI paths are workspace-relative so invocations from nested
    /// directories behave the same as invocations from the workspace root.
    #[must_use]
    pub fn resolve_cli_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        self.resolve_workspace_path(path)
    }

    /// Reports whether a rule runs, from the profile and the overrides in `rules`.
    #[must_use]
    pub fn rule_enabled(&self, rule_id: &str) -> bool {
        RuleSettings::new(analyzer().catalog().rules(), &self.rules)
            .with_profile(self.profile)
            .is_enabled(rule_id)
    }

    #[must_use]
    pub fn severity_for(&self, rule_id: &str, default: Severity) -> Severity {
        self.rules
            .get(rule_id)
            .map_or(default, |rule| rule.severity_or(default))
    }

    #[must_use]
    pub fn confidence_for(&self, rule_id: &str, default: Confidence) -> Confidence {
        self.rules
            .get(rule_id)
            .map_or(default, |rule| rule.confidence_or(default))
    }
}
