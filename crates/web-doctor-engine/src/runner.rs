use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use web_doctor_core::rust_rules::unparsed_source;
use web_doctor_core::{
    Baseline, Diagnostic, DoctorReport, FailOn, IntroducedOnlyComparison, JsonReport, OutputFormat,
    Profile, RuleContext, RuleSettings, RuleSeverity, RunStats, SourceRange, Tool,
    OUTPUT_SCHEMA_VERSION,
};

use crate::baseline::read_baseline;
use crate::cache::{stable_hash, ROUTE_MODULE_GRAPH_VERSION};
use crate::catalog::Catalog;
use crate::config::{DoctorConfig, IncludeBase};
use crate::context::{AnalysisContext, Indexes};
use crate::diagnostic_pipeline::{apply_introduced_only, process_diagnostics};
use crate::framework::Framework;
use crate::model::{
    DependencyIndex, FileCacheKey, FileOverlay, Project, ScanCacheKey, SourceIndex, WorkspaceInfo,
};
use crate::path_filter::PathFilter;
use crate::scan_thread::on_scan_thread;
use crate::shared_rules::{
    no_app_diagnostic, no_app_metadata, registry, SharedRules, NO_APP, UNPARSED_SOURCE,
};
use crate::source_index::build_source_index_with_overlays;
use crate::workspace::{DiscoverOptions, Discovery};
use crate::{DoctorError, DoctorResult};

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
pub(crate) struct CheckRun<T> {
    pub report: DoctorReport<T>,
    pub config: DoctorConfig,
    pub stats: RunStats,
    pub scanned_files: Vec<FileCacheKey>,
    pub selected_packages: Vec<String>,
    pub empty_packages: Vec<String>,
}

/// Runs the checks of a set of frameworks and the shared workspace checks.
///
/// Build it once per process and keep it, because its rule texts are never freed.
pub struct Analyzer {
    frameworks: Vec<&'static dyn Framework>,
    shared: SharedRules,
    catalog: Catalog,
}

impl Analyzer {
    #[must_use]
    pub fn new(frameworks: &[&'static dyn Framework]) -> Self {
        let shared = registry(no_app_metadata(frameworks));
        let catalog = Catalog::new(frameworks, shared.rules().iter().cloned());
        Self {
            frameworks: frameworks.to_vec(),
            shared,
            catalog,
        }
    }

    #[must_use]
    pub const fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Runs every enabled check.
    ///
    /// The scan runs on its own thread, so repeated calls do not accumulate parsed source in
    /// the calling thread. Its stack is 16 MiB, or `RUST_MIN_STACK` bytes if that is larger.
    /// A panic in the scan resumes in the caller.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] when the workspace, its configuration or a source file cannot
    /// be read, or when the thread cannot start.
    pub fn check<T: Tool + Send>(&self, options: &CheckOptions) -> DoctorResult<DoctorReport<T>> {
        on_scan_thread(|| Ok(self.check_with_config(options)?.0.report))
    }

    /// Runs the same checks as [`check`](Self::check) and marks the report as editor mode.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] in the same cases as [`check`](Self::check).
    pub fn check_for_editor<T: Tool + Send>(
        &self,
        options: &CheckOptions,
    ) -> DoctorResult<DoctorReport<T>> {
        on_scan_thread(|| {
            let (project, config) = self.load_project(options)?;
            self.analyze_for_editor(options, project, config)
        })
    }

    /// Reads the workspace, its configuration and its sources on the calling thread.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] in the same cases as [`check`](Self::check).
    pub fn load_project(&self, options: &CheckOptions) -> DoctorResult<(Project, DoctorConfig)> {
        self.scan(options, &self.discover(options)?)
    }

    /// Like [`load_project`](Self::load_project), with every package in Cargo's resolved graph.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] in the same cases as [`check`](Self::check), and when Cargo
    /// cannot resolve the graph.
    pub fn load_project_with_dependencies(
        &self,
        options: &CheckOptions,
    ) -> DoctorResult<(Project, DependencyIndex, DoctorConfig)> {
        let discovery = self.discover(options)?;
        let (config, include_base) = self.load_config(options, &discovery)?;
        let (workspace, dependencies) = discovery.resolved()?;
        let project = scan_sources(
            workspace,
            &dependencies,
            &config,
            include_base,
            &options.overlays,
        )?;
        Ok((project, dependencies, config))
    }

    pub(crate) fn resolve_dependencies(
        &self,
        options: &CheckOptions,
    ) -> DoctorResult<DependencyIndex> {
        let discovery = self.discover(options)?;
        let (config, include_base) = self.load_config(options, &discovery)?;
        let (workspace, dependencies) = discovery.resolved()?;
        validate_path_globs(&workspace, &config, include_base)?;
        Ok(dependencies)
    }

    /// Runs diagnostics for the baseline commands, which need every finding.
    pub(crate) fn check_for_baseline<T: Tool>(
        &self,
        options: &CheckOptions,
    ) -> DoctorResult<CheckRun<T>> {
        let (project, config) = self.load_project(options)?;
        self.analyze_for_baseline(options, project, config)
    }

    /// Reads a baseline, relative to the workspace root, and runs the diagnostics it is compared with.
    pub(crate) fn check_against_baseline<T: Tool>(
        &self,
        options: &CheckOptions,
        path: &Utf8Path,
    ) -> DoctorResult<(Utf8PathBuf, Baseline, CheckRun<T>)> {
        let absolute_baseline = path
            .is_absolute()
            .then(|| read_baseline(path))
            .transpose()?;
        let discovery = self.discover(options)?;
        let path = discovery.root().join(path);
        let baseline = match absolute_baseline {
            Some(baseline) => baseline,
            None => read_baseline(&path)?,
        };
        let (project, config) = self.scan(options, &discovery)?;
        let run = self.analyze_for_baseline(options, project, config)?;
        Ok((path, baseline, run))
    }

    pub(crate) fn check_with_config<T: Tool>(
        &self,
        options: &CheckOptions,
    ) -> DoctorResult<(CheckRun<T>, Duration)> {
        self.with_project(options, &self.discover(options)?, |project, config| {
            let baseline = configured_baseline(options, &config)?;
            self.analyze(options, project, config, baseline.as_ref())
        })
    }

    pub(crate) fn frameworks(&self) -> &[&'static dyn Framework] {
        &self.frameworks
    }

    /// Calls `run` for each active framework. They share the indexes of the run.
    pub(crate) fn run_frameworks<R>(
        &self,
        project: &Project,
        config: &DoctorConfig,
        settings: &RuleSettings<'_>,
        run: impl Fn(&'static dyn Framework, AnalysisContext<'_>) -> R,
    ) -> Vec<R> {
        let frameworks = self.active_frameworks(&project.workspace);
        let indexes = Indexes::default();
        AnalysisContext::for_each(&frameworks, project, config, settings, &indexes)
            .map(|context| run(context.framework(), context))
            .collect()
    }

    /// The frameworks that the workspace depends on, or all of them when it depends on none.
    fn active_frameworks(&self, workspace: &WorkspaceInfo) -> Vec<&'static dyn Framework> {
        let is_used = |framework: &&'static dyn Framework| {
            workspace
                .packages
                .iter()
                .any(|package| package.depends_on(framework.dependency()))
        };
        let used = self
            .frameworks
            .iter()
            .copied()
            .filter(is_used)
            .collect::<Vec<_>>();
        if used.is_empty() {
            self.frameworks.clone()
        } else {
            used
        }
    }

    pub(crate) fn discovery(&self, options: DiscoverOptions) -> DoctorResult<Discovery> {
        let dependencies = self
            .frameworks
            .iter()
            .map(|framework| framework.dependency())
            .collect();
        Discovery::new(options, dependencies)
    }

    fn discover(&self, options: &CheckOptions) -> DoctorResult<Discovery> {
        self.discovery(discover_options(options))
    }

    fn analyze_for_editor<T: Tool>(
        &self,
        options: &CheckOptions,
        project: Project,
        mut config: DoctorConfig,
    ) -> DoctorResult<DoctorReport<T>> {
        config
            .rules
            .entry(UNPARSED_SOURCE.to_string())
            .or_default()
            .severity
            .get_or_insert(RuleSeverity::Info);
        let baseline = configured_baseline(options, &config)?;
        let mut report = self
            .analyze(options, project, config, baseline.as_ref())?
            .report;
        report.mark_editor();
        Ok(report)
    }

    fn analyze_for_baseline<T: Tool>(
        &self,
        options: &CheckOptions,
        project: Project,
        config: DoctorConfig,
    ) -> DoctorResult<CheckRun<T>> {
        let unparsed = unparsed_files(&project);
        if !unparsed.is_empty() {
            return Err(DoctorError::Cli {
                message: format!(
                    "baseline commands need every source file to parse; fix or exclude these files:\n  {}",
                    unparsed.join("\n  ")
                ),
            });
        }
        self.analyze(options, project, config, None)
    }

    fn analyze<T: Tool>(
        &self,
        options: &CheckOptions,
        mut project: Project,
        config: DoctorConfig,
        baseline: Option<&Baseline>,
    ) -> DoctorResult<CheckRun<T>> {
        let settings = self.catalog.settings(&config);
        let (diagnostics, routes_detected) = self.run_rules(&project, &config, &settings);
        let stats = RunStats {
            packages_selected: project.workspace.selected_packages.len(),
            source_files_scanned: project.source_index.distinct_files().count(),
            routes_detected,
        };
        let changed_ranges = if options.introduced_only {
            options.changed_ranges.as_slice()
        } else {
            &[]
        };
        let processed = process_diagnostics(
            &self.frameworks,
            diagnostics,
            &mut project,
            &config,
            &settings,
            baseline,
            changed_ranges,
        );
        let empty_packages = project
            .workspace
            .selected_packages
            .iter()
            .filter(|name| project.source_index.package_files(name).next().is_none())
            .cloned()
            .collect();

        let report = DoctorReport::from_processed(
            project.workspace.root,
            config.profile,
            config.fail_on,
            processed,
        );
        let report = maybe_apply_introduced_only(report, options, &config)?;
        Ok(CheckRun {
            report,
            config,
            stats,
            scanned_files: project.cache_key.files,
            selected_packages: project.workspace.selected_packages,
            empty_packages,
        })
    }

    /// Returns the raw findings and the number of routes.
    fn run_rules(
        &self,
        project: &Project,
        config: &DoctorConfig,
        settings: &RuleSettings<'_>,
    ) -> (Vec<Diagnostic>, usize) {
        let context = RuleContext { project, config };
        let mut diagnostics = self.shared.run(&context, settings);
        if let Some(metadata) = self.catalog.find(NO_APP) {
            diagnostics.extend(no_app_diagnostic(
                metadata,
                &self.frameworks,
                &project.workspace,
            ));
        }
        let mut routes = 0;
        for analysis in self.run_frameworks(project, config, settings, Framework::analyze) {
            diagnostics.extend(analysis.diagnostics);
            routes += analysis.routes;
        }
        (diagnostics, routes)
    }

    fn load_config(
        &self,
        options: &CheckOptions,
        discovery: &Discovery,
    ) -> DoctorResult<(DoctorConfig, IncludeBase)> {
        let (mut config, include_base) = DoctorConfig::load_with_include_base(
            &self.catalog,
            discovery.root(),
            options.config_path.as_deref(),
            options.profile,
            options.format,
        )?;
        apply_check_option_overrides(&mut config, options);
        Ok((config, include_base))
    }

    fn scan(
        &self,
        options: &CheckOptions,
        discovery: &Discovery,
    ) -> DoctorResult<(Project, DoctorConfig)> {
        let (loaded, _) =
            self.with_project(options, discovery, |project, config| Ok((project, config)))?;
        Ok(loaded)
    }

    fn with_project<R>(
        &self,
        options: &CheckOptions,
        discovery: &Discovery,
        finish: impl Fn(Project, DoctorConfig) -> DoctorResult<R>,
    ) -> DoctorResult<(R, Duration)> {
        let (config, include_base) = self.load_config(options, discovery)?;
        let scan = |workspace, config: DoctorConfig| {
            let started = Instant::now();
            let project = scan_sources(
                workspace,
                &DependencyIndex::default(),
                &config,
                include_base,
                &options.overlays,
            )?;
            let result = finish(project, config)?;
            Ok((result, started.elapsed()))
        };
        if options.locked
            && options.baseline.is_none()
            && !config.baseline.enabled
            && !options.introduced_only
            && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1)
        {
            discovery.analyze_workspace(|workspace| scan(workspace, config.clone()))
        } else {
            scan(discovery.workspace()?, config)
        }
    }
}

impl fmt::Debug for Analyzer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self.frameworks.iter().map(|framework| framework.name());
        formatter
            .debug_struct("Analyzer")
            .field("frameworks", &names.collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

/// A workspace and its configuration, loaded once for repeated editor checks.
#[derive(Debug, Clone)]
pub struct LoadedWorkspace<'a> {
    analyzer: &'a Analyzer,
    options: CheckOptions,
    config: DoctorConfig,
    include_base: IncludeBase,
    workspace: WorkspaceInfo,
}

impl<'a> LoadedWorkspace<'a> {
    /// Resolves the workspace and its configuration for checks with `analyzer`.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] when Cargo rejects the workspace or the configuration is invalid.
    pub fn load(analyzer: &'a Analyzer, options: CheckOptions) -> DoctorResult<Self> {
        on_scan_thread(|| Self::resolve(analyzer, options))
    }

    fn resolve(analyzer: &'a Analyzer, options: CheckOptions) -> DoctorResult<Self> {
        let discovery = analyzer.discover(&options)?;
        let (config, include_base) = analyzer.load_config(&options, &discovery)?;
        let workspace = discovery.workspace()?;
        validate_path_globs(&workspace, &config, include_base)?;
        Ok(Self {
            analyzer,
            options,
            config,
            include_base,
            workspace,
        })
    }

    /// Scans the current sources with in-memory file overlays.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError`] when a source file or the baseline cannot be read.
    pub fn check<T: Tool + Send>(&self, overlays: &[FileOverlay]) -> DoctorResult<DoctorReport<T>> {
        on_scan_thread(|| {
            let project = scan_sources(
                self.workspace.clone(),
                &DependencyIndex::default(),
                &self.config,
                self.include_base,
                overlays,
            )?;
            self.analyzer
                .analyze_for_editor(&self.options, project, self.config.clone())
        })
    }
}

/// Lists each file that failed to parse with its position and parser message.
pub(crate) fn unparsed_files(project: &Project) -> Vec<String> {
    project
        .source_index
        .unparsed()
        .map(|(file, error)| {
            let span = unparsed_source::span(file.rust_source(), error);
            let path = project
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

fn maybe_apply_introduced_only<T: Tool>(
    report: DoctorReport<T>,
    options: &CheckOptions,
    config: &DoctorConfig,
) -> DoctorResult<DoctorReport<T>> {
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

fn scan_sources(
    workspace: WorkspaceInfo,
    dependencies: &DependencyIndex,
    config: &DoctorConfig,
    include_base: IncludeBase,
    overlays: &[FileOverlay],
) -> DoctorResult<Project> {
    let source_index =
        build_source_index_with_overlays(&workspace, config, include_base, overlays)?;
    let cache_key = build_cache_key(&source_index, config, &workspace, dependencies)?;
    Ok(Project {
        workspace,
        source_index,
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
