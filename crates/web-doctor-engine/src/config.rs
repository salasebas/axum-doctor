use std::collections::BTreeMap;
use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};
use web_doctor_core::{FailOn, OutputConfig, OutputFormat, Profile, RuleConfig, SuppressionConfig};

use crate::catalog::Catalog;
use crate::identifiers::is_identifier;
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
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] when the file is unreadable, invalid or names a rule that
    /// `catalog` does not accept.
    pub fn load(
        catalog: &Catalog,
        workspace_root: &Utf8Path,
        explicit_config: Option<&Utf8Path>,
        profile: Option<Profile>,
        format: Option<OutputFormat>,
    ) -> DoctorResult<Self> {
        Self::load_with_include_base(catalog, workspace_root, explicit_config, profile, format)
            .map(|(config, _)| config)
    }

    pub(crate) fn load_with_include_base(
        catalog: &Catalog,
        workspace_root: &Utf8Path,
        explicit_config: Option<&Utf8Path>,
        profile: Option<Profile>,
        format: Option<OutputFormat>,
    ) -> DoctorResult<(Self, IncludeBase)> {
        let workspace_root = absolute_path(workspace_root, "workspace root")?;
        let mut include_base = IncludeBase::Package;
        let mut fail_on_explicit = false;
        let mut config = if let Some(path) = find_config_path(&workspace_root, explicit_config)? {
            let file_config = read_config_file(catalog, &path)?;
            if file_config
                .raw
                .get("paths")
                .and_then(|paths| paths.get("include"))
                .is_some()
            {
                include_base = IncludeBase::Workspace;
            }
            fail_on_explicit = file_config.fail_on_explicit;
            Self {
                origin: ConfigOrigin::config_file(&workspace_root, &path),
                ..file_config.config
            }
        } else {
            Self {
                origin: ConfigOrigin::workspace(&workspace_root),
                ..Self::default()
            }
        };
        config.apply_env_overrides(&mut fail_on_explicit);
        if let Some(profile) = profile {
            config.profile = profile;
        }
        if let Some(format) = format {
            config.output.format = format;
        }
        config.apply_profile_defaults(fail_on_explicit);
        Ok((config, include_base))
    }

    /// Resolves a path declared by the loaded config file.
    ///
    /// Relative paths are resolved from the config directory, or from the
    /// workspace root when no config file was loaded.
    #[must_use]
    pub(crate) fn resolve_config_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        self.origin.config_dir.join(path)
    }

    /// Resolves a path supplied directly on the CLI.
    ///
    /// Relative CLI paths are workspace-relative so invocations from nested
    /// directories behave the same as invocations from the workspace root.
    #[must_use]
    pub(crate) fn resolve_cli_path(&self, path: &Utf8Path) -> Utf8PathBuf {
        self.origin.workspace_root.join(path)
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

    fn apply_profile_defaults(&mut self, fail_on_explicit: bool) {
        if !fail_on_explicit {
            self.fail_on = FailOn::for_profile(self.profile);
        }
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
    pub auth_extractors: Vec<String>,
    pub auth_middleware: Vec<String>,
    pub public_paths: Vec<String>,
    pub health_paths: Vec<String>,
    /// Functions that start a server for debugging or internal use only.
    pub internal_listeners: Vec<String>,
}

impl Default for DetectConfig {
    fn default() -> Self {
        Self {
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
            internal_listeners: Vec::new(),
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

fn read_config_file(catalog: &Catalog, path: &Utf8Path) -> DoctorResult<ConfigFile> {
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
    validate_config(catalog, path, &config, &raw)?;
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
    "paths",
    "detect",
    "output",
    "baseline",
    "suppression",
    "rules",
];
const PATHS_FIELDS: &[&str] = &["include", "exclude"];
const DETECT_FIELDS: &[&str] = &[
    "auth_extractors",
    "auth_middleware",
    "public_paths",
    "health_paths",
    "internal_listeners",
];
const OUTPUT_FIELDS: &[&str] = &["format", "show_confidence", "show_rule_docs"];
const BASELINE_FIELDS: &[&str] = &["file", "enabled"];
const SUPPRESSION_FIELDS: &[&str] = &["require_reason", "show_suppressions"];
const RULE_FIELDS: &[&str] = &["enabled", "severity", "confidence"];

fn validate_config(
    catalog: &Catalog,
    origin: &Utf8Path,
    config: &DoctorConfig,
    raw_config: &toml::Table,
) -> DoctorResult<()> {
    if config.version != 1 {
        return Err(config_error(format!(
            "unsupported config version `{}` in `{origin}`; supported version is `1`",
            config.version
        )));
    }

    validate_raw_config(catalog, origin, raw_config)?;
    for rule_id in config.rules.keys() {
        validate_rule_id(catalog, origin, rule_id)?;
    }
    validate_rust_names(origin, "auth_extractors", &config.detect.auth_extractors)?;
    validate_rust_names(origin, "auth_middleware", &config.detect.auth_middleware)?;
    validate_rust_names(
        origin,
        "internal_listeners",
        &config.detect.internal_listeners,
    )?;
    Ok(())
}

fn validate_rust_names(origin: &Utf8Path, field: &str, names: &[String]) -> DoctorResult<()> {
    match names.iter().find(|name| !is_identifier(name)) {
        Some(name) => Err(config_error(format!(
            "`detect.{field}` in `{origin}` contains `{name}`; use a Rust name without its path, such as `CurrentUser`"
        ))),
        None => Ok(()),
    }
}

fn validate_raw_config(
    catalog: &Catalog,
    path: &Utf8Path,
    table: &toml::Table,
) -> DoctorResult<()> {
    validate_top_level_fields(path, table)?;
    validate_nested_table(path, table, "paths", PATHS_FIELDS)?;
    validate_nested_table(path, table, "detect", DETECT_FIELDS)?;
    validate_nested_table(path, table, "output", OUTPUT_FIELDS)?;
    validate_nested_table(path, table, "baseline", BASELINE_FIELDS)?;
    validate_nested_table(path, table, "suppression", SUPPRESSION_FIELDS)?;
    validate_rules(catalog, path, table)?;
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

fn validate_rules(catalog: &Catalog, path: &Utf8Path, root: &toml::Table) -> DoctorResult<()> {
    let Some(rules) = root.get("rules").and_then(toml::Value::as_table) else {
        return Ok(());
    };
    for (rule_id, value) in rules {
        validate_rule_id(catalog, path, rule_id)?;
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

fn validate_rule_id(catalog: &Catalog, path: &Utf8Path, rule_id: &str) -> DoctorResult<()> {
    if catalog.find(rule_id).is_some() {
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
pub(crate) fn default_config_toml(profile: Profile) -> String {
    format!(
        r#"version = 1
profile = "{}"
fail_on = "error"
respect_gitignore = true
"#,
        profile.as_str()
    )
}
