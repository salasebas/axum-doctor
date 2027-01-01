use std::collections::BTreeSet;
use std::fs;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};

use crate::baseline::read_baseline;
use crate::cache::{stable_hash, ROUTE_MODULE_GRAPH_VERSION};
use crate::config::{DoctorConfig, IncludeBase, RuleSeverity};
use crate::diagnostic_pipeline::{apply_introduced_only, process_diagnostics};
use crate::model::{
    Baseline, DependencyIndex, DoctorReport, FailOn, FileCacheKey, FileOverlay, OutputFormat,
    Profile, ProjectSnapshot, ScanCacheKey, SourceIndex, SourceRange, WorkspaceInfo,
    OUTPUT_SCHEMA_VERSION,
};
use crate::path_filter::PathFilter;
use crate::report_schema::JsonReport;
use crate::route_index::build_route_index;
use crate::rule::RuleContext;
use crate::rules::{built_in_rules, RuleProject, UNPARSED_SOURCE};
use crate::source_index::build_source_index_with_overlays;
use crate::workspace::{DiscoverOptions, Discovery};
use crate::{DoctorError, DoctorResult};
use web_doctor_core::{rust_rules::unparsed_source, IntroducedOnlyComparison};

/// Options for a check run.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CheckOptions {
    pub manifest_path: Option<Utf8PathBuf>,
    pub package: Option<String>,
    pub workspace: bool,
    pub all: bool,
    pub exclude: Vec<String>,
    pub locked: bool,
    pub offline: bool,
    pub config_path: Option<Utf8PathBuf>,
    pub profile: Option<Profile>,
    pub format: Option<OutputFormat>,
    pub fail_on: Option<FailOn>,
    pub max_warnings: Option<usize>,
    pub include_low_confidence: Option<bool>,
    pub show_suppressions: Option<bool>,
    pub baseline: Option<Utf8PathBuf>,
    pub overlays: Vec<FileOverlay>,
    pub introduced_only: bool,
    pub base_report: Option<Utf8PathBuf>,
    /// Absolute or workspace-relative paths for introduced-only filtering.
    pub changed_files: Vec<Utf8PathBuf>,
    /// Ranges with absolute or workspace-relative paths for introduced-only filtering.
    pub changed_ranges: Vec<SourceRange>,
}

/// Internal check result that preserves resolved configuration for CLI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckRun {
    pub report: DoctorReport,
    pub config: DoctorConfig,
    pub stats: crate::model::RunStats,
    pub scanned_files: Vec<FileCacheKey>,
    pub selected_packages: Vec<String>,
    pub empty_packages: Vec<String>,
}

/// Runs the currently registered diagnostics.
pub fn run(options: &CheckOptions) -> DoctorResult<DoctorReport> {
    let (run, _) = run_with_config(options, |_| {})?;
    Ok(run.report)
}

/// Runs diagnostics for editor integrations using the same scanner and rules as `check`.
pub fn run_editor(options: &CheckOptions) -> DoctorResult<DoctorReport> {
    let (snapshot, config) = build_snapshot_with_warnings(options, |_| {})?;
    analyze_for_editor(options, snapshot, config)
}

#[derive(Debug, Clone)]
pub(crate) struct LoadedWorkspace {
    options: CheckOptions,
    config: DoctorConfig,
    include_base: IncludeBase,
    workspace: WorkspaceInfo,
}

impl LoadedWorkspace {
    pub fn load(options: CheckOptions) -> DoctorResult<Self> {
        let discovery = Discovery::new(discover_options(&options))?;
        let (config, include_base) = load_config(&options, &discovery, |_| {})?;
        let workspace = discovery.workspace()?;
        validate_path_globs(&workspace, &config, include_base)?;
        Ok(Self {
            options,
            config,
            include_base,
            workspace,
        })
    }

    pub fn run_editor(&self, overlays: &[FileOverlay]) -> DoctorResult<DoctorReport> {
        let snapshot = scan_sources(
            self.workspace.clone(),
            DependencyIndex::default(),
            &self.config,
            self.include_base,
            overlays,
        )?;
        analyze_for_editor(&self.options, snapshot, self.config.clone())
    }
}

fn analyze_for_editor(
    options: &CheckOptions,
    snapshot: ProjectSnapshot,
    mut config: DoctorConfig,
) -> DoctorResult<DoctorReport> {
    config
        .rules
        .entry(UNPARSED_SOURCE.to_string())
        .or_default()
        .severity
        .get_or_insert(RuleSeverity::Info);
    let baseline = configured_baseline(options, &config)?;
    let mut report = analyze(options, snapshot, config, baseline.as_ref())?.report;
    report.mark_editor();
    Ok(report)
}

/// Runs diagnostics for the baseline commands, which need every finding.
pub(crate) fn run_for_baseline(
    options: &CheckOptions,
    on_retired_rule: fn(&str),
) -> DoctorResult<CheckRun> {
    let (snapshot, config) = build_snapshot_with_warnings(options, on_retired_rule)?;
    analyze_for_baseline(options, snapshot, config)
}

/// Reads a baseline, relative to the workspace root, and runs the diagnostics it is compared with.
pub(crate) fn run_against_baseline(
    options: &CheckOptions,
    path: &Utf8Path,
    on_retired_rule: fn(&str),
) -> DoctorResult<(Utf8PathBuf, Baseline, CheckRun)> {
    let absolute_baseline = path
        .is_absolute()
        .then(|| read_baseline(path))
        .transpose()?;
    let discovery = Discovery::new(discover_options(options))?;
    let path = discovery.root().join(path);
    let baseline = match absolute_baseline {
        Some(baseline) => baseline,
        None => read_baseline(&path)?,
    };
    let (snapshot, config) = build_snapshot(options, &discovery, on_retired_rule, GraphUse::Skip)?;
    let run = analyze_for_baseline(options, snapshot, config)?;
    Ok((path, baseline, run))
}

fn analyze_for_baseline(
    options: &CheckOptions,
    snapshot: ProjectSnapshot,
    config: DoctorConfig,
) -> DoctorResult<CheckRun> {
    let unparsed = unparsed_files(&snapshot);
    if !unparsed.is_empty() {
        return Err(DoctorError::Cli {
            message: format!(
                "baseline commands need every source file to parse; fix or exclude these files:\n  {}",
                unparsed.join("\n  ")
            ),
        });
    }
    analyze(options, snapshot, config, None)
}

pub(crate) fn run_with_config(
    options: &CheckOptions,
    on_retired_rule: fn(&str),
) -> DoctorResult<(CheckRun, Duration)> {
    let discovery = Discovery::new(discover_options(options))?;
    with_snapshot(
        options,
        &discovery,
        on_retired_rule,
        GraphUse::Skip,
        |snapshot, config| {
            let baseline = configured_baseline(options, &config)?;
            analyze(options, snapshot, config, baseline.as_ref())
        },
    )
}

/// Lists each file that failed to parse with its position and parser message.
pub(crate) fn unparsed_files(snapshot: &ProjectSnapshot) -> Vec<String> {
    snapshot
        .source_index
        .unparsed()
        .map(|(file, error)| {
            let span = unparsed_source::span(file.rust_source(), error);
            let path = snapshot
                .workspace
                .root
                .join(&file.relative_path)
                .components()
                .collect::<Utf8PathBuf>();
            format!("{path}:{}:{}: {error}", span.line, span.column)
        })
        .collect()
}

fn configured_baseline(
    options: &CheckOptions,
    config: &DoctorConfig,
) -> DoctorResult<Option<Baseline>> {
    let path = if let Some(path) = options.baseline.as_deref() {
        config.resolve_cli_path(path)
    } else if config.baseline.enabled {
        config.resolve_config_path(config.baseline.file.as_path())
    } else {
        return Ok(None);
    };
    read_baseline(&path).map(Some)
}

fn analyze(
    options: &CheckOptions,
    snapshot: ProjectSnapshot,
    config: DoctorConfig,
    baseline: Option<&Baseline>,
) -> DoctorResult<CheckRun> {
    let registry = built_in_rules();
    let project = RuleProject::new(snapshot);
    let context = RuleContext {
        project: &project,
        config: &config,
    };
    let settings = config.rule_settings();
    let raw_diagnostics = registry.run(&context, &settings);
    let mut snapshot = project.snapshot;
    let stats = crate::model::RunStats {
        packages_selected: snapshot.workspace.selected_packages.len(),
        source_files_scanned: snapshot.source_index.distinct_files().count(),
        routes_detected: snapshot.route_index.routes.len(),
    };
    let changed_ranges = if options.introduced_only {
        options.changed_ranges.as_slice()
    } else {
        &[]
    };
    let processed = process_diagnostics(
        raw_diagnostics,
        &mut snapshot,
        &config,
        &settings,
        baseline,
        changed_ranges,
    );
    let empty_packages = snapshot
        .workspace
        .selected_packages
        .iter()
        .filter(|name| snapshot.source_index.package_files(name).next().is_none())
        .cloned()
        .collect();

    let report = DoctorReport::from_processed(
        snapshot.workspace.root,
        config.profile,
        config.fail_on,
        processed,
    );
    let report = maybe_apply_introduced_only(report, options, &config)?;
    Ok(CheckRun {
        report,
        config,
        stats,
        scanned_files: snapshot.cache_key.files,
        selected_packages: snapshot.workspace.selected_packages,
        empty_packages,
    })
}

fn maybe_apply_introduced_only(
    report: DoctorReport,
    options: &CheckOptions,
    config: &DoctorConfig,
) -> DoctorResult<DoctorReport> {
    if !options.introduced_only {
        return Ok(report);
    }

    let Some(base_report_path) = options.base_report.as_deref() else {
        return Err(DoctorError::Cli {
            message: "--introduced-only requires --base-report".to_string(),
        });
    };
    let base_report_path = config.resolve_cli_path(base_report_path);
    let base_report = read_base_json_report(&base_report_path)?;
    let base_fingerprints = base_report
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.fingerprint.clone())
        .collect::<BTreeSet<_>>();
    let comparison = IntroducedOnlyComparison {
        base_fingerprints,
        base_diagnostic_count: base_report.diagnostics.len(),
        base: Some(base_report_path.to_string()),
        head: None,
        changed_files: options.changed_files.clone(),
        changed_ranges: options.changed_ranges.clone(),
    };
    Ok(apply_introduced_only(report, comparison))
}

fn read_base_json_report(path: &Utf8Path) -> DoctorResult<JsonReport> {
    let text = fs::read_to_string(path).map_err(|source| DoctorError::Io {
        message: format!("failed to read base report `{path}`"),
        source: source.to_string(),
    })?;
    let report =
        serde_json::from_str::<JsonReport>(&text).map_err(|source| DoctorError::Config {
            message: format!("failed to parse base report `{path}`"),
            source: Some(source.to_string()),
        })?;
    if report.version != OUTPUT_SCHEMA_VERSION {
        return Err(DoctorError::Config {
            message: format!(
                "base report `{path}` uses unsupported JSON schema version `{}`",
                report.version
            ),
            source: None,
        });
    }
    Ok(report)
}

/// Build the static project snapshot with its full dependency graph.
#[cfg(feature = "unstable-api")]
pub fn build_project_snapshot(
    options: &CheckOptions,
) -> DoctorResult<(ProjectSnapshot, DoctorConfig)> {
    let discovery = Discovery::new(discover_options(options))?;
    build_snapshot(options, &discovery, |_| {}, GraphUse::Always)
}

pub(crate) fn resolve_dependencies(
    options: &CheckOptions,
    on_retired_rule: fn(&str),
) -> DoctorResult<DependencyIndex> {
    let discovery = Discovery::new(discover_options(options))?;
    let (config, include_base) = load_config(options, &discovery, on_retired_rule)?;
    let (workspace, dependencies) = discovery.resolved()?;
    validate_path_globs(&workspace, &config, include_base)?;
    Ok(dependencies)
}

fn validate_path_globs(
    workspace: &WorkspaceInfo,
    config: &DoctorConfig,
    include_base: IncludeBase,
) -> DoctorResult<()> {
    if let Some(package) = workspace.selected().next() {
        PathFilter::for_package(package, config, include_base)?;
    }
    Ok(())
}

/// Builds the snapshot for the enabled rules.
pub(crate) fn build_snapshot_with_warnings(
    options: &CheckOptions,
    on_retired_rule: fn(&str),
) -> DoctorResult<(ProjectSnapshot, DoctorConfig)> {
    let discovery = Discovery::new(discover_options(options))?;
    build_snapshot(options, &discovery, on_retired_rule, GraphUse::Skip)
}

fn discover_options(options: &CheckOptions) -> DiscoverOptions {
    DiscoverOptions {
        manifest_path: options.manifest_path.clone(),
        package: options.package.clone(),
        workspace: options.workspace,
        all: options.all,
        exclude: options.exclude.clone(),
        locked: options.locked,
        offline: options.offline,
    }
}

#[derive(Clone, Copy)]
enum GraphUse {
    #[cfg(feature = "unstable-api")]
    Always,
    Skip,
}

fn build_snapshot(
    options: &CheckOptions,
    discovery: &Discovery,
    on_retired_rule: fn(&str),
    graph_use: GraphUse,
) -> DoctorResult<(ProjectSnapshot, DoctorConfig)> {
    let (snapshot, _) = with_snapshot(
        options,
        discovery,
        on_retired_rule,
        graph_use,
        |snapshot, config| Ok((snapshot, config)),
    )?;
    Ok(snapshot)
}

fn load_config(
    options: &CheckOptions,
    discovery: &Discovery,
    on_retired_rule: fn(&str),
) -> DoctorResult<(DoctorConfig, IncludeBase)> {
    let (mut config, include_base) = DoctorConfig::load_with_include_base(
        discovery.root(),
        options.config_path.as_deref(),
        options.profile,
        options.format,
        on_retired_rule,
    )?;
    apply_check_option_overrides(&mut config, options);
    Ok((config, include_base))
}

fn with_snapshot<T>(
    options: &CheckOptions,
    discovery: &Discovery,
    on_retired_rule: fn(&str),
    graph_use: GraphUse,
    finish: impl Fn(ProjectSnapshot, DoctorConfig) -> DoctorResult<T>,
) -> DoctorResult<(T, Duration)> {
    let (config, include_base) = load_config(options, discovery, on_retired_rule)?;
    let needs_graph = match graph_use {
        #[cfg(feature = "unstable-api")]
        GraphUse::Always => true,
        GraphUse::Skip => false,
    };
    let scan = |workspace, dependencies, config: DoctorConfig| {
        let started = Instant::now();
        let snapshot = scan_sources(
            workspace,
            dependencies,
            &config,
            include_base,
            &options.overlays,
        )?;
        let result = finish(snapshot, config)?;
        Ok((result, started.elapsed()))
    };
    if needs_graph {
        let (workspace, dependencies) = discovery.resolved()?;
        scan(workspace, dependencies, config)
    } else if options.locked
        && options.baseline.is_none()
        && !config.baseline.enabled
        && !options.introduced_only
        && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1)
    {
        discovery.analyze_workspace(|workspace| {
            scan(workspace, DependencyIndex::default(), config.clone())
        })
    } else {
        scan(discovery.workspace()?, DependencyIndex::default(), config)
    }
}

fn scan_sources(
    workspace: WorkspaceInfo,
    dependencies: DependencyIndex,
    config: &DoctorConfig,
    include_base: IncludeBase,
    overlays: &[FileOverlay],
) -> DoctorResult<ProjectSnapshot> {
    let mut source_index =
        build_source_index_with_overlays(&workspace, config, include_base, overlays)?;
    let route_index = build_route_index(&mut source_index, &workspace, config);
    let cache_key = build_cache_key(&source_index, config, &workspace, &dependencies)?;
    Ok(ProjectSnapshot {
        workspace,
        #[cfg(feature = "unstable-api")]
        dependencies,
        source_index,
        route_index,
        cache_key,
    })
}

fn apply_check_option_overrides(config: &mut DoctorConfig, options: &CheckOptions) {
    if let Some(fail_on) = options.fail_on {
        config.fail_on = fail_on;
    }
    if let Some(max_warnings) = options.max_warnings {
        config.max_warnings = Some(max_warnings);
    }
    if let Some(include_low_confidence) = options.include_low_confidence {
        config.include_low_confidence = include_low_confidence;
    }
    if let Some(show_suppressions) = options.show_suppressions {
        config.suppression.show_suppressions = show_suppressions;
    }
}

fn build_cache_key(
    source_index: &SourceIndex,
    config: &DoctorConfig,
    workspace: &WorkspaceInfo,
    dependencies: &DependencyIndex,
) -> DoctorResult<ScanCacheKey> {
    let config_json = serde_json::to_string(config).map_err(|source| DoctorError::Internal {
        message: "failed to hash scanner config".to_string(),
        source: Some(source.to_string()),
    })?;
    let cargo_json = serde_json::to_string(&(workspace, dependencies)).map_err(|source| {
        DoctorError::Internal {
            message: "failed to hash Cargo metadata".to_string(),
            source: Some(source.to_string()),
        }
    })?;
    let mut files = source_index
        .files
        .iter()
        .map(|file| FileCacheKey {
            package: file.package.clone(),
            path: file.scanned_path.clone(),
            real_path: file.relative_path.clone(),
            content_hash: file.content_hash.clone(),
            overlay_version: file.overlay_version.clone(),
        })
        .collect::<Vec<_>>();
    files.sort_by(|left, right| {
        left.package
            .cmp(&right.package)
            .then_with(|| left.path.cmp(&right.path))
    });

    files.dedup();
    Ok(ScanCacheKey {
        files,
        config_hash: stable_hash(&config_json),
        cargo_metadata_hash: stable_hash(&cargo_json),
        graph_version: ROUTE_MODULE_GRAPH_VERSION.to_string(),
    })
}
