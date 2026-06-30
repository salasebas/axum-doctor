use camino::Utf8PathBuf;

use crate::config::DoctorConfig;
use crate::diagnostic_pipeline::{
    process_diagnostics, BaselineData, DiagnosticPipelineInput, ScanContext,
};
use crate::model::{DoctorReport, OutputFormat, Profile, ProjectSnapshot};
use crate::route_index::build_route_index;
use crate::rule::RuleContext;
use crate::rules::built_in_rules;
use crate::source_index::build_source_index;
use crate::workspace::{discover_workspace, DiscoverOptions};
use crate::{DoctorResult, VERSION};

/// Options for a check run.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CheckOptions {
    pub manifest_path: Option<Utf8PathBuf>,
    pub package: Option<String>,
    pub workspace: bool,
    pub all: bool,
    pub exclude: Vec<String>,
    pub config_path: Option<Utf8PathBuf>,
    pub profile: Option<Profile>,
    pub format: Option<OutputFormat>,
    pub baseline: Option<Utf8PathBuf>,
}

/// Runs the currently registered diagnostics.
pub fn run(options: &CheckOptions) -> DoctorResult<DoctorReport> {
    let (mut snapshot, config) = build_project_snapshot(options)?;
    let registry = built_in_rules();
    let context = RuleContext {
        project: &snapshot,
        config: &config,
    };
    let raw_diagnostics = registry.run(&context);
    let baseline_path = if let Some(path) = options.baseline.as_deref() {
        Some(config.resolve_cli_path(path))
    } else if config.baseline.enabled {
        Some(config.resolve_config_path(config.baseline.file.as_path()))
    } else {
        None
    };
    let workspace_root = snapshot.workspace.root.clone();
    let processed = process_diagnostics(DiagnosticPipelineInput {
        raw_diagnostics,
        project: &mut snapshot,
        config: &config,
        baseline: baseline_path
            .as_deref()
            .map_or(BaselineData::Disabled, BaselineData::Path),
        scan: ScanContext {
            workspace_root: &workspace_root,
        },
    })?;

    let mut report = DoctorReport::new(
        snapshot.workspace.root,
        config.profile,
        config.fail_on,
        processed.diagnostics,
    );
    report.tool.version = VERSION.to_string();
    report.summary = processed.summary;
    Ok(report)
}

/// Build the static project snapshot used by rules and inspect commands.
pub fn build_project_snapshot(
    options: &CheckOptions,
) -> DoctorResult<(ProjectSnapshot, DoctorConfig)> {
    let discover_options = DiscoverOptions {
        manifest_path: options.manifest_path.clone(),
        package: options.package.clone(),
        workspace: options.workspace,
        all: options.all,
        exclude: options.exclude.clone(),
    };
    let (workspace, dependencies) = discover_workspace(&discover_options)?;
    let config = DoctorConfig::load(
        &workspace.root,
        options.config_path.as_deref(),
        options.profile,
        options.format,
    )?;
    let selected_packages = workspace.selected().collect::<Vec<_>>();
    let mut source_index = build_source_index(&selected_packages, &config)?;
    let route_index = build_route_index(&mut source_index, &config);
    let snapshot = ProjectSnapshot {
        workspace,
        dependencies,
        source_index,
        route_index,
    };
    Ok((snapshot, config))
}
