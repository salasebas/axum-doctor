use std::collections::BTreeMap;
use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use web_doctor_core::RuleSettings;
pub use web_doctor_core::{ColorChoice, OutputConfig, RuleConfig, RuleSeverity, SuppressionConfig};

use crate::identifiers::is_identifier;
use crate::model::{Confidence, FailOn, OutputFormat, Profile, Severity};
use crate::rule::RuleRegistry;
use crate::rules::{built_in_rules, retired_rule};
use crate::{DoctorError, DoctorResult};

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
    pub project: ProjectConfig,
    pub paths: PathsConfig,
    pub detect: DetectConfig,
    pub output: OutputConfig,
    pub baseline: BaselineConfig,
    pub suppression: SuppressionConfig,
    pub rules: BTreeMap<String, RuleConfig>,
}

impl Default for DoctorConfig {
    fn default() -> Self {
        let profile = Profile::Prod;
        Self {
            version: 1,
            origin: ConfigOrigin::default(),
            profile,
            fail_on: FailOn::for_profile(profile),
            respect_gitignore: true,
            include_low_confidence: false,
            max_warnings: None,
            project: ProjectConfig::default(),
            paths: PathsConfig::default(),
            detect: DetectConfig::default(),
            output: OutputConfig::default(),
            baseline: BaselineConfig::default(),
            suppression: SuppressionConfig::default(),
            rules: BTreeMap::new(),
        }
    }
}

fn config_env(key: &str) -> Option<String> {
    ["WEB_DOCTOR", "AXUM_DOCTOR"]
        .into_iter()
        .find_map(|prefix| std::env::var(format!("{prefix}_{key}")).ok())
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum IncludeBase {
    Package,
    Workspace,
}

impl DoctorConfig {
    /// Loads config from defaults plus the first matching config file.
    pub fn load(
        workspace_root: &Utf8Path,
        explicit_config: Option<&Utf8Path>,
        profile: Option<Profile>,
        format: Option<OutputFormat>,
    ) -> DoctorResult<Self> {
        Self::load_with_include_base(workspace_root, explicit_config, profile, format, |_| {})
            .map(|(config, _)| config)
    }

    pub(crate) fn load_with_include_base(
        workspace_root: &Utf8Path,
        explicit_config: Option<&Utf8Path>,
        profile: Option<Profile>,
        format: Option<OutputFormat>,
        on_retired_rule: fn(&str),
    ) -> DoctorResult<(Self, IncludeBase)> {
        let workspace_root = absolute_path(workspace_root, "workspace root")?;
        let mut include_base = IncludeBase::Package;
        let mut fail_on_explicit = false;
        let mut raw_config = None;
        let mut config = Self {
            origin: ConfigOrigin::workspace(&workspace_root),
            ..Self::default()
        };
        if let Some(path) = find_config_path(&workspace_root, explicit_config)? {
            let file_config = read_config_file(&path)?;
            if file_config
                .raw
                .get("paths")
                .and_then(|paths| paths.get("include"))
                .is_some()
            {
                include_base = IncludeBase::Workspace;
            }
            fail_on_explicit = file_config.fail_on_explicit;
            config.merge(file_config.config);
            config.origin = ConfigOrigin::config_file(&workspace_root, &path);
            raw_config = Some((path, file_config.raw));
        }
        config.apply_env_overrides(&mut fail_on_explicit);
        if let Some(profile) = profile {
            config.profile = profile;
        }
        if let Some(format) = format {
            config.output.format = format;
        }
        config.apply_profile_defaults(fail_on_explicit);
        validate_config(&config, raw_config.as_ref())?;
        config.rules.retain(|id, _| {
            if retired_rule(id).is_some() {
                on_retired_rule(id);
                return false;
            }
            true
        });
        Ok((config, include_base))
    }

    /// Resolves a path declared by the loaded config file.
    ///
    /// Relative paths are resolved from the config directory, or from the
    /// workspace root when no config file was loaded.
    #[must_use]
    pub fn resolve_config_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        resolve_path(&self.origin.config_dir, path)
    }

    /// Resolves a workspace-scoped path.
    ///
    /// Relative paths are resolved from the workspace root tracked when config
    /// was loaded.
    #[must_use]
    pub fn resolve_workspace_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        resolve_path(&self.origin.workspace_root, path)
    }

    /// Resolves a path supplied directly on the CLI.
    ///
    /// Relative CLI paths are workspace-relative so invocations from nested
    /// directories behave the same as invocations from the workspace root.
    #[must_use]
    pub fn resolve_cli_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        self.resolve_workspace_path(path)
    }

    fn apply_env_overrides(&mut self, fail_on_explicit: &mut bool) {
        if let Some(profile) = config_env("PROFILE").and_then(|value| parse_profile(&value)) {
            self.profile = profile;
        }
        if let Some(fail_on) = config_env("FAIL_ON").and_then(|value| parse_fail_on(&value)) {
            self.fail_on = fail_on;
            *fail_on_explicit = true;
        }
        if let Some(format) = config_env("FORMAT").and_then(|value| parse_format(&value)) {
            self.output.format = format;
        }
        if let Some(value) = config_env("INCLUDE_LOW_CONFIDENCE") {
            self.include_low_confidence = matches!(value.as_str(), "1" | "true" | "yes" | "on");
        }
    }

    fn merge(&mut self, other: Self) {
        self.version = other.version;
        self.profile = other.profile;
        self.fail_on = other.fail_on;
        self.respect_gitignore = other.respect_gitignore;
        self.include_low_confidence = other.include_low_confidence;
        self.max_warnings = other.max_warnings.or(self.max_warnings);
        self.project = other.project;
        self.paths = other.paths;
        self.detect = other.detect;
        self.output = other.output;
        self.baseline = other.baseline;
        self.suppression = other.suppression;
        self.rules.extend(other.rules);
    }

    fn apply_profile_defaults(&mut self, fail_on_explicit: bool) {
        if !fail_on_explicit {
            self.fail_on = FailOn::for_profile(self.profile);
        }
    }

    /// Reports whether a rule runs, from its default and the overrides in `rules`.
    #[must_use]
    pub fn rule_enabled(&self, rule_id: &str) -> bool {
        retired_rule(rule_id).is_none() && self.rule_settings().is_enabled(rule_id)
    }

    pub(crate) fn rule_settings(&self) -> RuleSettings<'_> {
        built_in_rules().settings(&self.rules)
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

/// Location metadata for the loaded configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigOrigin {
    pub workspace_root: Utf8PathBuf,
    pub config_file: Option<Utf8PathBuf>,
    pub config_dir: Utf8PathBuf,
}

impl ConfigOrigin {
    fn workspace(workspace_root: &Utf8Path) -> Self {
        Self {
            workspace_root: workspace_root.to_path_buf(),
            config_file: None,
            config_dir: workspace_root.to_path_buf(),
        }
    }

    fn config_file(workspace_root: &Utf8Path, config_file: &Utf8Path) -> Self {
        let config_dir = config_file
            .parent()
            .map(Utf8Path::to_path_buf)
            .unwrap_or_else(|| workspace_root.to_path_buf());
        Self {
            workspace_root: workspace_root.to_path_buf(),
            config_file: Some(config_file.to_path_buf()),
            config_dir,
        }
    }
}

impl Default for ConfigOrigin {
    fn default() -> Self {
        Self {
            workspace_root: Utf8PathBuf::new(),
            config_file: None,
            config_dir: Utf8PathBuf::new(),
        }
    }
}

/// Project-level assumptions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectConfig {
    pub app_type: AppType,
    pub runtime: RuntimeKind,
    pub behind_proxy: bool,
    pub uses_browser_clients: bool,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            app_type: AppType::PublicApi,
            runtime: RuntimeKind::Container,
            behind_proxy: false,
            uses_browser_clients: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppType {
    #[default]
    PublicApi,
    InternalApi,
    Saas,
    WorkerApi,
    Library,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Container,
    BareMetal,
    Serverless,
    #[default]
    Unknown,
}

/// Include/exclude paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathsConfig {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

impl Default for PathsConfig {
    fn default() -> Self {
        Self {
            include: vec!["src/**/*.rs".to_string()],
            exclude: vec![
                "target/**".to_string(),
                ".git/**".to_string(),
                "node_modules/**".to_string(),
                "generated/**".to_string(),
                ".migrated/**".to_string(),
            ],
        }
    }
}

/// Detection configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectConfig {
    pub axum_app_roots: Vec<String>,
    pub state_types: Vec<String>,
    pub auth_extractors: Vec<String>,
    pub auth_middleware: Vec<String>,
    pub public_paths: Vec<String>,
    pub health_paths: Vec<String>,
    pub readiness_paths: Vec<String>,
    pub metrics_paths: Vec<String>,
}

impl Default for DetectConfig {
    fn default() -> Self {
        Self {
            axum_app_roots: vec![
                "src/main.rs".to_string(),
                "src/app.rs".to_string(),
                "src/http.rs".to_string(),
            ],
            state_types: vec![
                "AppState".to_string(),
                "ServerState".to_string(),
                "ApiState".to_string(),
            ],
            auth_extractors: vec![
                "Auth".to_string(),
                "AuthSession".to_string(),
                "AuthUser".to_string(),
                "AuthenticatedUser".to_string(),
                "Authorization".to_string(),
                "UserAuth".to_string(),
                "CurrentUser".to_string(),
                "SessionUser".to_string(),
                "RequireAuth".to_string(),
                "AdminUser".to_string(),
            ],
            auth_middleware: vec![
                "auth_layer".to_string(),
                "RequireAuthorizationLayer".to_string(),
                "AsyncRequireAuthorizationLayer".to_string(),
                "ValidateRequestHeaderLayer".to_string(),
                "login_required".to_string(),
                "permission_required".to_string(),
            ],
            public_paths: vec![
                "/health".to_string(),
                "/healthz".to_string(),
                "/ready".to_string(),
                "/readyz".to_string(),
                "/metrics".to_string(),
                "/docs".to_string(),
                "/openapi.json".to_string(),
                "/login".to_string(),
                "/signup".to_string(),
            ],
            health_paths: vec!["/health".to_string(), "/healthz".to_string()],
            readiness_paths: vec!["/ready".to_string(), "/readyz".to_string()],
            metrics_paths: vec!["/metrics".to_string()],
        }
    }
}

/// Baseline configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BaselineConfig {
    pub file: Utf8PathBuf,
    pub enabled: bool,
}

impl Default for BaselineConfig {
    fn default() -> Self {
        Self {
            file: Utf8PathBuf::from("axum-doctor-baseline.json"),
            enabled: false,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ExplicitFailOn {
    fail_on: Option<FailOn>,
}

struct ConfigFile {
    config: DoctorConfig,
    fail_on_explicit: bool,
    raw: toml::Table,
}

pub(crate) fn find_config_path(
    workspace_root: &Utf8Path,
    explicit_config: Option<&Utf8Path>,
) -> DoctorResult<Option<Utf8PathBuf>> {
    if let Some(path) = explicit_config {
        return absolute_path(path, "config path").map(Some);
    }

    Ok([
        "web-doctor.toml",
        ".web-doctor.toml",
        "axum-doctor.toml",
        ".axum-doctor.toml",
    ]
    .iter()
    .map(|candidate| workspace_root.join(candidate))
    .find(|path| path.exists()))
}

fn read_config_file(path: &Utf8Path) -> DoctorResult<ConfigFile> {
    let text = fs::read_to_string(path).map_err(|source| DoctorError::Config {
        message: format!("failed to read config `{path}`"),
        source: Some(source.to_string()),
    })?;
    let raw = toml::from_str(&text).map_err(|source| DoctorError::Config {
        message: format!("failed to parse config `{path}`"),
        source: Some(source.to_string()),
    })?;
    let explicit =
        toml::from_str::<ExplicitFailOn>(&text).map_err(|source| DoctorError::Config {
            message: format!("failed to parse config `{path}`"),
            source: Some(source.to_string()),
        })?;
    let config = toml::from_str(&text).map_err(|source| DoctorError::Config {
        message: format!("failed to parse config `{path}`"),
        source: Some(source.to_string()),
    })?;
    Ok(ConfigFile {
        config,
        fail_on_explicit: explicit.fail_on.is_some(),
        raw,
    })
}

const TOP_LEVEL_FIELDS: &[&str] = &[
    "version",
    "profile",
    "fail_on",
    "respect_gitignore",
    "include_low_confidence",
    "max_warnings",
    "project",
    "paths",
    "detect",
    "output",
    "baseline",
    "suppression",
    "rules",
];
const PROJECT_FIELDS: &[&str] = &[
    "app_type",
    "runtime",
    "behind_proxy",
    "uses_browser_clients",
];
const PATHS_FIELDS: &[&str] = &["include", "exclude"];
const DETECT_FIELDS: &[&str] = &[
    "axum_app_roots",
    "state_types",
    "auth_extractors",
    "auth_middleware",
    "public_paths",
    "health_paths",
    "readiness_paths",
    "metrics_paths",
];
const OUTPUT_FIELDS: &[&str] = &["format", "color", "show_confidence", "show_rule_docs"];
const BASELINE_FIELDS: &[&str] = &["file", "enabled"];
const SUPPRESSION_FIELDS: &[&str] = &["require_reason", "show_suppressions"];
const RULE_FIELDS: &[&str] = &["enabled", "severity", "confidence"];

fn validate_config(
    config: &DoctorConfig,
    raw_config: Option<&(Utf8PathBuf, toml::Table)>,
) -> DoctorResult<()> {
    let origin = config
        .origin
        .config_file
        .as_deref()
        .unwrap_or(&config.origin.workspace_root);
    if config.version != 1 {
        return Err(config_error(format!(
            "unsupported config version `{}` in `{origin}`; supported version is `1`",
            config.version
        )));
    }

    let registry = built_in_rules();
    if let Some((path, table)) = raw_config {
        validate_raw_config(path, table, registry)?;
    }
    for rule_id in config.rules.keys() {
        validate_rule_id(origin, rule_id, registry)?;
    }
    validate_auth_markers(origin, "auth_extractors", &config.detect.auth_extractors)?;
    validate_auth_markers(origin, "auth_middleware", &config.detect.auth_middleware)?;
    Ok(())
}

fn validate_auth_markers(origin: &Utf8Path, field: &str, markers: &[String]) -> DoctorResult<()> {
    match markers.iter().find(|marker| !is_identifier(marker)) {
        Some(marker) => Err(config_error(format!(
            "`detect.{field}` in `{origin}` contains `{marker}`; use a Rust name without its path, such as `CurrentUser`"
        ))),
        None => Ok(()),
    }
}

fn validate_raw_config(
    path: &Utf8Path,
    table: &toml::Table,
    registry: &RuleRegistry,
) -> DoctorResult<()> {
    validate_top_level_fields(path, table)?;
    validate_nested_table(path, table, "project", PROJECT_FIELDS)?;
    validate_nested_table(path, table, "paths", PATHS_FIELDS)?;
    validate_nested_table(path, table, "detect", DETECT_FIELDS)?;
    validate_nested_table(path, table, "output", OUTPUT_FIELDS)?;
    validate_nested_table(path, table, "baseline", BASELINE_FIELDS)?;
    validate_nested_table(path, table, "suppression", SUPPRESSION_FIELDS)?;
    validate_rules(path, table, registry)?;
    Ok(())
}

fn validate_top_level_fields(path: &Utf8Path, table: &toml::Table) -> DoctorResult<()> {
    for key in table.keys() {
        match key.as_str() {
            "deep" => {
                return Err(config_error(format!(
                    "deprecated config field `deep` in `{path}` is not supported; remove it"
                )));
            }
            "extensions" => {
                return Err(config_error(format!(
                    "reserved config section `[extensions]` in `{path}` is not supported yet"
                )));
            }
            "package" | "packages" => {
                return Err(config_error(format!(
                    "package override config section `[{key}]` in `{path}` is not supported yet"
                )));
            }
            _ if !TOP_LEVEL_FIELDS.contains(&key.as_str()) => {
                return Err(config_error(format!(
                    "unknown config field `{key}` in `{path}`"
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_nested_table(
    path: &Utf8Path,
    root: &toml::Table,
    section: &str,
    known_fields: &[&str],
) -> DoctorResult<()> {
    if let Some(table) = root.get(section).and_then(toml::Value::as_table) {
        validate_known_table_fields(path, section, table, known_fields)?;
    }
    Ok(())
}

fn validate_rules(
    path: &Utf8Path,
    root: &toml::Table,
    registry: &RuleRegistry,
) -> DoctorResult<()> {
    let Some(rules) = root.get("rules").and_then(toml::Value::as_table) else {
        return Ok(());
    };
    for (rule_id, value) in rules {
        validate_rule_id(path, rule_id, registry)?;
        if let Some(table) = value.as_table() {
            validate_known_table_fields(path, &format!("rules.{rule_id}"), table, RULE_FIELDS)?;
        }
    }
    Ok(())
}

fn validate_known_table_fields(
    path: &Utf8Path,
    prefix: &str,
    table: &toml::Table,
    known_fields: &[&str],
) -> DoctorResult<()> {
    for key in table.keys() {
        if !known_fields.contains(&key.as_str()) {
            return Err(config_error(format!(
                "unknown config field `{prefix}.{key}` in `{path}`"
            )));
        }
    }
    Ok(())
}

fn validate_rule_id(path: &Utf8Path, rule_id: &str, registry: &RuleRegistry) -> DoctorResult<()> {
    if registry.find(rule_id).is_some() || retired_rule(rule_id).is_some() {
        return Ok(());
    }
    Err(config_error(format!(
        "unknown rule id `{rule_id}` in config `{path}`. Use the `rules` subcommand to list supported rules"
    )))
}

fn config_error(message: String) -> DoctorError {
    DoctorError::Config {
        message,
        source: None,
    }
}

fn parse_profile(value: &str) -> Option<Profile> {
    match value {
        "dev" => Some(Profile::Dev),
        "ci" => Some(Profile::Ci),
        "prod" => Some(Profile::Prod),
        "public-api" => Some(Profile::PublicApi),
        "internal-api" => Some(Profile::InternalApi),
        "saas" => Some(Profile::Saas),
        _ => None,
    }
}

fn parse_fail_on(value: &str) -> Option<FailOn> {
    match value {
        "off" => Some(FailOn::Off),
        "info" => Some(FailOn::Info),
        "warn" => Some(FailOn::Warn),
        "error" => Some(FailOn::Error),
        "critical" => Some(FailOn::Critical),
        _ => None,
    }
}

fn parse_format(value: &str) -> Option<OutputFormat> {
    match value {
        "human" => Some(OutputFormat::Human),
        "json" => Some(OutputFormat::Json),
        "sarif" => Some(OutputFormat::Sarif),
        _ => None,
    }
}

fn resolve_path(base: &Utf8Path, path: &Utf8Path) -> Utf8PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn absolute_path(path: &Utf8Path, label: &str) -> DoctorResult<Utf8PathBuf> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }

    let cwd = std::env::current_dir().map_err(|source| DoctorError::Config {
        message: format!("failed to resolve {label}"),
        source: Some(source.to_string()),
    })?;
    let cwd = Utf8PathBuf::from_path_buf(cwd).map_err(|path| DoctorError::Config {
        message: format!(
            "failed to resolve {label}; current directory is not valid UTF-8: {}",
            path.display()
        ),
        source: None,
    })?;
    Ok(cwd.join(path))
}

/// Returns the minimal default config written by `init`.
#[must_use]
pub fn default_config_toml(profile: Profile) -> String {
    format!(
        r#"version = 1
profile = "{}"
fail_on = "error"
respect_gitignore = true

[project]
app_type = "public_api"
runtime = "container"
behind_proxy = true
uses_browser_clients = false
"#,
        profile.as_str()
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn config_validation_rejects_unsupported_version() -> Result<(), Box<dyn std::error::Error>> {
        let message = config_error_message("version = 2\n")?;

        assert!(message.contains("unsupported config version `2`"));
        assert!(message.contains("supported version is `1`"));
        Ok(())
    }

    #[test]
    fn config_validation_rejects_unknown_top_level_field() -> Result<(), Box<dyn std::error::Error>>
    {
        let message = config_error_message(
            r#"version = 1
mystery_token = "SHOULD_NOT_RENDER"
"#,
        )?;

        assert!(message.contains("mystery_token"));
        assert!(!message.contains("SHOULD_NOT_RENDER"));
        Ok(())
    }

    #[test]
    fn config_validation_rejects_unknown_nested_field() -> Result<(), Box<dyn std::error::Error>> {
        let message = config_error_message(
            r#"version = 1

[output]
formatter = "json"
"#,
        )?;

        assert!(message.contains("output.formatter"));
        Ok(())
    }

    #[test]
    fn retired_overrides_cannot_enable_a_rule() -> Result<(), Box<dyn std::error::Error>> {
        for id in ["AXD1001", "AXD1004", "AXD4001", "AXD12001"] {
            let config = load_config(&format!("[rules.{id}]\nenabled = true\n"))??;
            assert!(!config.rules.contains_key(id), "{id}");
            assert!(!config.rule_enabled(id), "{id}");
            assert!(config.rule_enabled("AXD2003"));
        }
        Ok(())
    }

    #[test]
    fn config_validation_rejects_auth_markers_that_are_not_names(
    ) -> Result<(), Box<dyn std::error::Error>> {
        for (field, marker) in [
            ("auth_extractors", ""),
            ("auth_extractors", "auth::User"),
            ("auth_middleware", "auth_layer("),
            ("auth_middleware", " auth_layer"),
            ("auth_middleware", "r#auth_layer"),
        ] {
            let message = config_error_message(&format!(
                "version = 1\n[detect]\n{field} = [\"valid_name\", \"{marker}\"]\n"
            ))?;
            let expected = format!("`detect.{field}`");
            assert!(message.contains(&expected), "{message}");
            assert!(message.contains(&format!("`{marker}`")), "{message}");
        }
        Ok(())
    }

    #[test]
    fn config_validation_rejects_unknown_rule_id() -> Result<(), Box<dyn std::error::Error>> {
        let message = config_error_message(
            r#"version = 1

[rules]
AXD9999 = "warn"
"#,
        )?;

        assert!(message.contains("unknown rule id `AXD9999`"));
        assert!(!message.contains("AXD0007"));
        Ok(())
    }

    #[test]
    fn config_validation_rejects_reserved_sections() -> Result<(), Box<dyn std::error::Error>> {
        let extensions = config_error_message(
            r#"version = 1

[extensions]
secret = "SHOULD_NOT_RENDER"
"#,
        )?;
        assert!(extensions.contains("reserved config section `[extensions]`"));
        assert!(!extensions.contains("SHOULD_NOT_RENDER"));

        let packages = config_error_message(
            r#"version = 1

[packages.api]
profile = "ci"
"#,
        )?;
        assert!(packages.contains("package override config section `[packages]`"));
        Ok(())
    }

    #[test]
    fn rule_tables_resolve_against_the_default_of_each_rule(
    ) -> Result<(), Box<dyn std::error::Error>> {
        for (config, opt_in, on_by_default) in [
            ("", false, true),
            ("[rules]\nRULE = 'warn'", true, true),
            ("[rules]\nRULE = 'off'", false, false),
            ("[rules.RULE]", false, true),
            ("[rules.RULE]\nenabled = true", true, true),
            ("[rules.RULE]\nenabled = false", false, false),
            ("[rules.RULE]\nseverity = 'warn'", true, true),
            ("[rules.RULE]\nseverity = 'off'", false, false),
            ("[rules.RULE]\nconfidence = 'high'", true, true),
            (
                "[rules.RULE]\nseverity = 'warn'\nconfidence = 'high'",
                true,
                true,
            ),
            (
                "[rules.RULE]\nenabled = false\nseverity = 'error'",
                false,
                false,
            ),
            (
                "[rules.RULE]\nenabled = true\nseverity = 'off'",
                false,
                false,
            ),
        ] {
            for (rule_id, expected) in [("AXD9001", opt_in), ("AXD2003", on_by_default)] {
                let config = load_config(&config.replace("RULE", rule_id))??;
                assert_eq!(config.rule_enabled(rule_id), expected, "{:?}", config.rules);
            }
        }
        Ok(())
    }

    fn config_error_message(text: &str) -> Result<String, Box<dyn std::error::Error>> {
        let result = load_config(text)?;
        match result {
            Ok(_) => Err(std::io::Error::other("config should fail validation").into()),
            Err(error) => {
                assert_eq!(error.exit_code(), 2);
                Ok(error.to_string())
            }
        }
    }

    fn load_config(
        text: &str,
    ) -> Result<Result<DoctorConfig, DoctorError>, Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        fs::write(directory.path().join("axum-doctor.toml"), text)?;
        let workspace_root = utf8_path(directory.path().to_path_buf())?;
        Ok(DoctorConfig::load(&workspace_root, None, None, None))
    }

    fn utf8_path(path: PathBuf) -> Result<Utf8PathBuf, Box<dyn std::error::Error>> {
        Utf8PathBuf::from_path_buf(path)
            .map_err(|path| format!("path is not UTF-8: {}", path.display()).into())
    }
}
