use std::fs;
use std::process::ExitCode;
use std::time::Instant;

use camino::{Utf8Path, Utf8PathBuf};
use clap::{ArgGroup, Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use web_doctor_core::Tool;

use crate::baseline::{read_baseline, write_baseline, write_baseline_file};
use crate::config::{default_config_toml, DoctorConfig, IncludeBase, RuleSeverity};
use crate::model::{AxumDoctor, Confidence, FailOn, OutputFormat, Profile, ProjectSnapshot};
use crate::output::{
    render_github_annotations, render_report_with_runtime_options, render_rule_catalog_sarif,
    RenderOptions, VerboseMetrics,
};
use crate::rules::{built_in_rules, retired_rule};
use crate::runner::{
    build_snapshot_with_warnings, run_for_baseline, run_with_config, unparsed_files, CheckOptions,
};
use crate::workspace::{discover_workspace, DiscoverOptions};
use crate::{DoctorError, DoctorResult};

/// Check Rust web backends for production issues. Currently supports Axum.
#[derive(Debug, Parser)]
pub struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    #[command(flatten)]
    default_check: CheckArgs,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run production-readiness checks.
    Check(CheckArgs),
    /// Create a minimal configuration file.
    Init(InitArgs),
    /// Explain a rule offline.
    Explain(ExplainArgs),
    /// List built-in rules.
    Rules(RulesArgs),
    /// Manage a baseline file.
    Baseline(BaselineArgs),
    /// Inspect inferred project data.
    Inspect(InspectArgs),
    /// Run CI defaults.
    Ci(CheckArgs),
}

#[derive(Debug, Clone, Args)]
pub struct CheckArgs {
    #[command(flatten)]
    scan: ScanArgs,
    /// Output format.
    #[arg(long, value_enum)]
    format: Option<FormatArg>,
    /// Exit threshold for diagnostics.
    #[arg(long, value_enum)]
    fail_on: Option<FailOnArg>,
    /// Allow up to this many warning diagnostics before failing.
    #[arg(long)]
    max_warnings: Option<usize>,
    /// Include low-confidence diagnostics.
    #[arg(long)]
    include_low_confidence: bool,
    /// Show diagnostics that match inline suppressions.
    #[arg(long)]
    show_suppressions: bool,
    /// Baseline JSON file.
    #[arg(long)]
    baseline: Option<Utf8PathBuf>,
    /// Show only diagnostics absent from a base JSON report.
    #[arg(long, requires = "base_report")]
    introduced_only: bool,
    /// Base JSON report for introduced-only comparison.
    #[arg(long, requires = "introduced_only")]
    base_report: Option<Utf8PathBuf>,
    /// Emit GitHub Actions workflow command annotations to stderr.
    #[arg(long)]
    github_annotations: bool,
    /// Suppress normal stdout report output.
    #[arg(long)]
    quiet: bool,
    /// Show timing, scan counters, and selected packages in human output.
    #[arg(short, long)]
    verbose: bool,
    /// Write rendered output to a file.
    #[arg(long)]
    output: Option<Utf8PathBuf>,
}

#[derive(Debug, Clone, Args)]
struct ScanArgs {
    /// Path to Cargo.toml.
    #[arg(long)]
    manifest_path: Option<Utf8PathBuf>,
    /// Package to analyze.
    #[arg(short, long)]
    package: Option<String>,
    /// Analyze all workspace packages.
    #[arg(long)]
    workspace: bool,
    /// Analyze all packages, including packages without direct axum dependencies.
    #[arg(long)]
    all: bool,
    /// Exclude a workspace package.
    #[arg(long)]
    exclude: Vec<String>,
    /// Pass --locked to cargo metadata so Cargo.lock must stay unchanged.
    #[arg(long)]
    locked: bool,
    /// Pass --offline to cargo metadata so Cargo cannot access the network.
    #[arg(long)]
    offline: bool,
    /// Path to the configuration file.
    #[arg(long)]
    config: Option<Utf8PathBuf>,
    /// Rule profile.
    #[arg(long, value_enum)]
    profile: Option<ProfileArg>,
}

#[derive(Debug, Args)]
struct InitArgs {
    /// Profile to write into the generated config.
    #[arg(long, value_enum, default_value_t = ProfileArg::Prod)]
    profile: ProfileArg,
    /// Overwrite an existing config file.
    #[arg(long)]
    yes: bool,
    /// Path to write instead of the default configuration file.
    #[arg(long)]
    config: Option<Utf8PathBuf>,
    /// Also write a GitHub Actions workflow.
    #[arg(long)]
    github_action: bool,
}

#[derive(Debug, Args)]
struct ExplainArgs {
    /// Rule id, for example AXD3005.
    rule_id: String,
    /// Output format.
    #[arg(long, value_enum, default_value_t = ExplainFormat::Human)]
    format: ExplainFormat,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ExplainFormat {
    Human,
    Json,
}

#[derive(Debug, Args)]
struct RulesArgs {
    /// Output format.
    #[arg(long, value_enum, default_value_t = FormatArg::Human)]
    format: FormatArg,
    /// Filter by category name.
    #[arg(long)]
    category: Option<String>,
}

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("operation")
        .required(true)
        .multiple(false)
        .args(["write", "check", "prune"])
))]
struct BaselineArgs {
    /// Write a baseline from the current findings.
    #[arg(long)]
    write: bool,
    /// Check whether the baseline has stale entries.
    #[arg(long)]
    check: bool,
    /// Remove stale entries from the baseline.
    #[arg(long)]
    prune: bool,
    /// Path to baseline JSON.
    #[arg(long, default_value = "axum-doctor-baseline.json")]
    output: Utf8PathBuf,
    #[command(flatten)]
    scan: ScanArgs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BaselineOperation {
    Write,
    Check,
    Prune,
}

impl BaselineArgs {
    fn operation(&self) -> BaselineOperation {
        if self.write {
            BaselineOperation::Write
        } else if self.check {
            BaselineOperation::Check
        } else {
            BaselineOperation::Prune
        }
    }
}

#[derive(Debug, Args)]
struct InspectArgs {
    #[command(subcommand)]
    command: InspectCommand,
}

#[derive(Debug, Subcommand)]
enum InspectCommand {
    /// Show resolved effective configuration.
    Config(ScanArgs),
    /// Show inferred Axum routes.
    Routes(ScanArgs),
    /// Show Rust modules and imports used by static resolution.
    Modules(ScanArgs),
    /// Show relevant dependency versions.
    Deps(ScanArgs),
    /// Show stable public Rust API facade symbols.
    PublicApi,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum FormatArg {
    Human,
    Json,
    Sarif,
}

impl From<FormatArg> for OutputFormat {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Human => Self::Human,
            FormatArg::Json => Self::Json,
            FormatArg::Sarif => Self::Sarif,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum FailOnArg {
    Off,
    Info,
    Warn,
    Error,
    Critical,
}

impl From<FailOnArg> for FailOn {
    fn from(value: FailOnArg) -> Self {
        match value {
            FailOnArg::Off => Self::Off,
            FailOnArg::Info => Self::Info,
            FailOnArg::Warn => Self::Warn,
            FailOnArg::Error => Self::Error,
            FailOnArg::Critical => Self::Critical,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProfileArg {
    Dev,
    Ci,
    Prod,
    PublicApi,
    InternalApi,
    Saas,
}

impl From<ProfileArg> for Profile {
    fn from(value: ProfileArg) -> Self {
        match value {
            ProfileArg::Dev => Self::Dev,
            ProfileArg::Ci => Self::Ci,
            ProfileArg::Prod => Self::Prod,
            ProfileArg::PublicApi => Self::PublicApi,
            ProfileArg::InternalApi => Self::InternalApi,
            ProfileArg::Saas => Self::Saas,
        }
    }
}

/// Run the CLI and return a process exit code.
pub fn run_cli() -> ExitCode {
    run_cli_for::<AxumDoctor>()
}

/// Run the Axum checks as the Cargo subcommand identified by `T::NAME`.
pub fn run_cli_for<T: Tool>() -> ExitCode {
    let subcommand = cargo_subcommand::<T>();
    let mut args = std::env::args_os().collect::<Vec<_>>();
    if args.get(1).is_some_and(|arg| arg == subcommand) {
        args.remove(1);
    }
    let mut matches = Cli::command()
        .name(T::NAME)
        .bin_name(format!("cargo {subcommand}"))
        .version(T::VERSION)
        .get_matches_from(args);
    let cli = Cli::from_arg_matches_mut(&mut matches).unwrap_or_else(|error| error.exit());
    match run_command::<T>(cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(error.exit_code())
        }
    }
}

fn cargo_subcommand<T: Tool>() -> &'static str {
    T::NAME.strip_prefix("cargo-").unwrap_or(T::NAME)
}

fn run_command<T: Tool>(cli: Cli) -> DoctorResult<ExitCode> {
    match cli.command {
        Some(Command::Check(args)) => run_check::<T>(args),
        Some(Command::Init(args)) => run_init(args, cargo_subcommand::<T>()),
        Some(Command::Explain(args)) => run_explain(args),
        Some(Command::Rules(args)) => run_rules::<T>(args),
        Some(Command::Baseline(args)) => run_baseline(args),
        Some(Command::Inspect(args)) => run_inspect(args),
        Some(Command::Ci(mut args)) => {
            args.scan.profile = Some(ProfileArg::Ci);
            args.scan.locked = true;
            run_check::<T>(args)
        }
        None => run_check::<T>(cli.default_check),
    }
}

fn warn_retired_rule(id: &str) {
    eprintln!("warning: ignoring retired rule `{id}`. Please remove its override from [rules].");
}

fn run_check<T: Tool>(args: CheckArgs) -> DoctorResult<ExitCode> {
    let started = Instant::now();
    let fail_on = args.fail_on.map(FailOn::from);
    let format = args.format.map(OutputFormat::from);
    let mut options = check_options_from_scan_args(args.scan, format, args.baseline);
    options.fail_on = fail_on;
    options.max_warnings = args.max_warnings;
    options.include_low_confidence = args.include_low_confidence.then_some(true);
    options.show_suppressions = args.show_suppressions.then_some(true);
    options.introduced_only = args.introduced_only;
    options.base_report = args.base_report;
    let run = run_with_config(&options, warn_retired_rule)?;
    for package in &run.empty_packages {
        eprintln!("warning: scanned 0 source files for package `{package}`. Check paths.include and paths.exclude.");
    }
    let report = run.report.with_tool::<T>();
    let render_options = RenderOptions {
        verbose: (args.verbose && run.config.output.format == OutputFormat::Human).then_some(
            VerboseMetrics {
                stats: run.stats,
                elapsed: started.elapsed(),
            },
        ),
    };
    let mut rendered =
        render_report_with_runtime_options(&report, &run.config.output, render_options)?;
    if render_options.verbose.is_some() {
        rendered.push_str(&format!(
            "  selected packages: {}\n",
            format_list(&run.selected_packages)
        ));
    }
    if args.github_annotations {
        let annotations = render_github_annotations(&report);
        if !annotations.is_empty() {
            eprintln!("{annotations}");
        }
    }
    if let Some(output) = args.output {
        fs::write(&output, format!("{rendered}\n")).map_err(|source| DoctorError::Io {
            message: format!("failed to write output `{output}`"),
            source: source.to_string(),
        })?;
    } else if !args.quiet {
        println!("{rendered}");
    }

    if report.has_failures(report.fail_on)
        || exceeds_max_warnings(report.summary.warn, run.config.max_warnings)
    {
        Ok(ExitCode::from(1))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn exceeds_max_warnings(warnings: usize, max_warnings: Option<usize>) -> bool {
    match max_warnings {
        Some(max_warnings) => warnings > max_warnings,
        None => false,
    }
}

fn run_init(args: InitArgs, subcommand: &str) -> DoctorResult<ExitCode> {
    let discover_options = DiscoverOptions::default();
    let (workspace, _) = discover_workspace(&discover_options)?;
    let path = match args.config {
        Some(path) => path,
        None => crate::config::find_config_path(&workspace.root, None)?
            .unwrap_or_else(|| workspace.root.join(format!("{subcommand}.toml"))),
    };
    if path.exists() && !args.yes {
        return Err(DoctorError::Cli {
            message: format!("config `{path}` already exists; pass --yes to overwrite"),
        });
    }
    fs::write(&path, default_config_toml(Profile::from(args.profile))).map_err(|source| {
        DoctorError::Io {
            message: format!("failed to write config `{path}`"),
            source: source.to_string(),
        }
    })?;
    println!("wrote {path}");
    if args.github_action {
        let workflow = workspace
            .root
            .join(format!(".github/workflows/{subcommand}.yml"));
        if workflow.exists() && !args.yes {
            return Err(DoctorError::Cli {
                message: format!("workflow `{workflow}` already exists; pass --yes to overwrite"),
            });
        }
        if let Some(parent) = workflow.parent() {
            fs::create_dir_all(parent).map_err(|source| DoctorError::Io {
                message: format!("failed to create workflow directory `{parent}`"),
                source: source.to_string(),
            })?;
        }
        fs::write(&workflow, github_action_template(subcommand)).map_err(|source| {
            DoctorError::Io {
                message: format!("failed to write workflow `{workflow}`"),
                source: source.to_string(),
            }
        })?;
        println!("wrote {workflow}");
    }
    Ok(ExitCode::SUCCESS)
}

fn run_explain(args: ExplainArgs) -> DoctorResult<ExitCode> {
    if let Some(page) = retired_rule(&args.rule_id) {
        match args.format {
            ExplainFormat::Human => print!("{page}"),
            ExplainFormat::Json => {
                let entry = serde_json::json!({
                    "id": args.rule_id,
                    "retired": true,
                    "explanation": page,
                });
                println!("{entry}");
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let registry = built_in_rules();
    let Some(metadata) = registry.find(&args.rule_id) else {
        return Err(DoctorError::Cli {
            message: format!("unknown rule `{}`", args.rule_id),
        });
    };
    if matches!(args.format, ExplainFormat::Json) {
        let text = web_doctor_core::render_rule_json(metadata).map_err(|source| {
            DoctorError::Internal {
                message: "failed to serialize rule".to_string(),
                source: Some(source.to_string()),
            }
        })?;
        println!("{text}");
        return Ok(ExitCode::SUCCESS);
    }
    println!("Rule: {}", metadata.id);
    println!("Title: {}", metadata.title);
    println!("Category: {}", metadata.category.as_str());
    println!("Enabled by default: {}", metadata.enabled_by_default);
    println!("Default severity: {}", metadata.default_severity.as_str());
    println!("Default confidence: {:?}", metadata.default_confidence);
    println!("Execution mode: {}", metadata.execution_mode.as_str());
    println!("Tags: {}", metadata.tags.join(", "));
    println!();
    println!("{}", metadata.explanation);
    println!();
    println!("Remediation: {}", metadata.remediation);
    if let Some(docs_url) = metadata.docs_url() {
        println!("Docs: {docs_url}");
    } else if let Some(reason) = metadata.docs_missing_reason() {
        println!("Docs: intentionally absent ({reason})");
    }
    Ok(ExitCode::SUCCESS)
}

fn run_rules<T: Tool>(args: RulesArgs) -> DoctorResult<ExitCode> {
    let registry = built_in_rules();
    let rules = registry
        .rules()
        .iter()
        .filter(|rule| match args.category.as_ref() {
            Some(category) => rule.category.as_str().eq_ignore_ascii_case(category),
            None => true,
        })
        .collect::<Vec<_>>();

    match OutputFormat::from(args.format) {
        OutputFormat::Human => {
            for rule in rules {
                println!(
                    "{}\t{}\t{}\t{}\t{} by default",
                    rule.id,
                    rule.category.as_str(),
                    rule.default_severity.as_str(),
                    rule.title,
                    if rule.enabled_by_default { "on" } else { "off" }
                );
            }
        }
        OutputFormat::Json => {
            let text = web_doctor_core::render_rule_catalog_json(rules).map_err(|source| {
                DoctorError::Internal {
                    message: "failed to serialize rules".to_string(),
                    source: Some(source.to_string()),
                }
            })?;
            println!("{text}");
        }
        OutputFormat::Sarif => {
            let text = render_rule_catalog_sarif::<T>(rules)?;
            println!("{text}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_baseline(args: BaselineArgs) -> DoctorResult<ExitCode> {
    match args.operation() {
        BaselineOperation::Write => {
            let check_options = check_options_from_scan_args(args.scan, None, None);
            let report = run_for_baseline(&check_options, warn_retired_rule)?.report;
            let output = resolve_baseline_path(&args.output, &report.workspace_root);
            write_baseline(&output, &report.diagnostics)?;
            println!(
                "wrote {} with {} findings",
                output,
                report.diagnostics.len()
            );
            Ok(ExitCode::SUCCESS)
        }
        BaselineOperation::Check => run_baseline_check(args.scan, args.output),
        BaselineOperation::Prune => run_baseline_prune(args.scan, args.output),
    }
}

fn run_baseline_check(scan: ScanArgs, output: Utf8PathBuf) -> DoctorResult<ExitCode> {
    let check_options = check_options_from_scan_args(scan, None, None);
    let output = resolve_baseline_path_from_options(&output, &check_options)?;
    let baseline = read_baseline(&output)?;
    let run = run_for_baseline(&check_options, warn_retired_rule)?;
    let stale = baseline.stale_count(&run.report.diagnostics, &run.config.rule_settings());
    if stale == 0 {
        println!("baseline {output} is fresh");
        Ok(ExitCode::SUCCESS)
    } else {
        println!("baseline {output} has {stale} stale entries");
        Ok(ExitCode::from(1))
    }
}

fn run_baseline_prune(scan: ScanArgs, output: Utf8PathBuf) -> DoctorResult<ExitCode> {
    let check_options = check_options_from_scan_args(scan, None, None);
    let output = resolve_baseline_path_from_options(&output, &check_options)?;
    let mut baseline = read_baseline(&output)?;
    let run = run_for_baseline(&check_options, warn_retired_rule)?;
    let removed = baseline.prune(&run.report.diagnostics, &run.config.rule_settings());
    if removed > 0 {
        write_baseline_file(&output, &baseline)?;
    }
    println!("removed {removed} stale baseline entries from {output}");
    Ok(ExitCode::SUCCESS)
}

fn resolve_baseline_path(path: &Utf8Path, workspace_root: &Utf8Path) -> Utf8PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace_root.join(path)
    }
}

fn resolve_baseline_path_from_options(
    path: &Utf8Path,
    options: &CheckOptions,
) -> DoctorResult<Utf8PathBuf> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }

    let discover_options = DiscoverOptions {
        manifest_path: options.manifest_path.clone(),
        package: options.package.clone(),
        workspace: options.workspace,
        all: options.all,
        exclude: options.exclude.clone(),
        locked: options.locked,
        offline: options.offline,
    };
    let (workspace, _) = discover_workspace(&discover_options)?;
    Ok(workspace.root.join(path))
}

fn run_inspect(args: InspectArgs) -> DoctorResult<ExitCode> {
    match args.command {
        InspectCommand::Config(check) => inspect_config(check),
        InspectCommand::Routes(check) => inspect_routes(check),
        InspectCommand::Modules(check) => inspect_modules(check),
        InspectCommand::Deps(check) => inspect_deps(check),
        InspectCommand::PublicApi => inspect_public_api(),
    }
}

fn inspect_config(args: ScanArgs) -> DoctorResult<ExitCode> {
    let discover_options = discover_options_from_scan_args(&args);
    let (workspace, _) = discover_workspace(&discover_options)?;
    let (config, include_base) = DoctorConfig::load_with_include_base(
        &workspace.root,
        args.config.as_deref(),
        args.profile.map(Profile::from),
        None,
        warn_retired_rule,
    )?;
    print_config(&config, include_base);
    Ok(ExitCode::SUCCESS)
}

fn print_config(config: &DoctorConfig, include_base: IncludeBase) {
    match &config.origin.config_file {
        Some(path) => println!("origin: {path}"),
        None => println!("origin: workspace defaults"),
    }
    println!("workspace_root: {}", config.origin.workspace_root);
    println!("config_dir: {}", config.origin.config_dir);
    println!("profile: {}", config.profile.as_str());
    println!("fail_on: {}", format_fail_on(config.fail_on));
    println!("respect_gitignore: {}", config.respect_gitignore);
    println!("include_low_confidence: {}", config.include_low_confidence);
    println!("max_warnings: {}", format_max_warnings(config.max_warnings));
    println!("paths.include: {}", format_list(&config.paths.include));
    let base = match include_base {
        IncludeBase::Package => "package",
        IncludeBase::Workspace => "workspace",
    };
    println!("paths.include_base: {base}");
    println!("paths.exclude: {}", format_list(&config.paths.exclude));
    println!("baseline.enabled: {}", config.baseline.enabled);
    println!(
        "baseline.file: {}",
        config.resolve_config_path(&config.baseline.file)
    );
    if config.rules.is_empty() {
        println!("rules: []");
    } else {
        println!("rules:");
        let settings = config.rule_settings();
        for (rule_id, rule) in &config.rules {
            println!(
                "  {rule_id}: enabled={} severity={} confidence={}",
                settings.is_enabled(rule_id),
                format_optional_rule_severity(rule.severity),
                format_optional_confidence(rule.confidence)
            );
        }
    }
}

fn inspect_routes(args: ScanArgs) -> DoctorResult<ExitCode> {
    let options = check_options_from_scan_args(args, None, None);
    let (snapshot, _) = build_snapshot_with_warnings(&options, warn_retired_rule)?;
    warn_about_unparsed_files(&snapshot);
    for package in snapshot.workspace.selected() {
        if snapshot
            .route_index
            .package_has_unresolved_routes(&package.name)
        {
            println!("Route coverage is partial for package `{}`.", package.name);
        }
    }
    for route in &snapshot.route_index.routes {
        println!(
            "{:<7} {:<32} {:<24} route_layers={} router_layers={} state={} confidence={:?} source={}:{}",
            route.method.as_str(),
            route.path,
            route
                .handler_qualified_path
                .as_deref()
                .or(route.handler_name.as_deref())
                .unwrap_or("-"),
            format_list(&route.route_layers),
            format_list(&route.router_layers),
            format_list(&route.state),
            route.confidence,
            route.span.file,
            route.span.line
        );
    }
    for router in &snapshot.route_index.routers {
        for fallback in &router.fallbacks {
            println!(
                "{:<7} {:<32} {:<24} router={} confidence={:?} source={}:{}",
                "FALLBACK",
                "-",
                fallback
                    .handler_qualified_path
                    .as_deref()
                    .or(fallback.handler.as_deref())
                    .unwrap_or("-"),
                router.label.as_deref().unwrap_or(router.id.as_str()),
                fallback.confidence,
                fallback.span.file,
                fallback.span.line
            );
        }
    }
    for unresolved in &snapshot.route_index.unresolved_references {
        println!(
            "{:<7} {:<32} {:<24} router={} confidence={:?} source={}:{}",
            "UNRESOLVED",
            format!("{:?}", unresolved.kind),
            unresolved.reference,
            unresolved.router_id,
            unresolved.confidence,
            unresolved.span.file,
            unresolved.span.line
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn warn_about_unparsed_files(snapshot: &ProjectSnapshot) {
    for file in unparsed_files(snapshot) {
        eprintln!("warning: could not parse {file}");
    }
}

fn inspect_modules(args: ScanArgs) -> DoctorResult<ExitCode> {
    let options = check_options_from_scan_args(args, None, None);
    let (snapshot, _) = build_snapshot_with_warnings(&options, warn_retired_rule)?;
    warn_about_unparsed_files(&snapshot);
    for package in snapshot.workspace.selected() {
        for target in &package.targets {
            println!(
                "{:<6} {:<32} kind={} source={}",
                "TARGET",
                format!("{}::{}", package.name, target.name),
                target.kind.join(","),
                target.src_path
            );
        }
    }
    for file in &snapshot.source_index.files {
        println!(
            "{:<6} {:<32} file={}",
            "FILE",
            format_module_path(&file.module_path),
            file.relative_path
        );
        for module in &file.modules {
            println!(
                "{:<6} {:<32} kind={:?} source={}:{}",
                "MOD",
                format_module_path(&module.module_path),
                module.kind,
                module.span.file,
                module.span.line
            );
        }
        for import in &file.uses {
            let visibility = if import.is_public { "pub" } else { "private" };
            let kind = if import.is_glob { "glob" } else { "named" };
            println!(
                "{:<6} {:<32} target={} visibility={} kind={} source={}:{}",
                "USE",
                import.alias,
                import.target.join("::"),
                visibility,
                kind,
                import.span.file,
                import.span.line
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn format_list(values: &[String]) -> String {
    format!("[{}]", values.join(", "))
}

fn format_module_path(path: &[String]) -> String {
    if path.is_empty() {
        "crate".to_string()
    } else {
        path.join("::")
    }
}

fn inspect_deps(args: ScanArgs) -> DoctorResult<ExitCode> {
    let options = check_options_from_scan_args(args, None, None);
    let (snapshot, _) = build_snapshot_with_warnings(&options, warn_retired_rule)?;
    for crate_name in [
        "axum",
        "tower",
        "tower-http",
        "tokio",
        "hyper",
        "http",
        "http-body",
        "sqlx",
        "reqwest",
        "tracing",
        "tracing-subscriber",
    ] {
        if let Some(versions) = snapshot.dependencies.versions_for(crate_name) {
            println!(
                "{:<20} {}",
                crate_name,
                versions.iter().cloned().collect::<Vec<_>>().join(", ")
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn inspect_public_api() -> DoctorResult<ExitCode> {
    for symbol in crate::api::public_api_symbols() {
        println!("{symbol}");
    }
    Ok(ExitCode::SUCCESS)
}

fn check_options_from_scan_args(
    args: ScanArgs,
    format: Option<OutputFormat>,
    baseline: Option<Utf8PathBuf>,
) -> CheckOptions {
    CheckOptions {
        manifest_path: args.manifest_path,
        package: args.package,
        workspace: args.workspace,
        all: args.all,
        exclude: args.exclude,
        locked: args.locked,
        offline: args.offline,
        config_path: args.config,
        profile: args.profile.map(Profile::from),
        format,
        baseline,
        ..CheckOptions::default()
    }
}

fn discover_options_from_scan_args(args: &ScanArgs) -> DiscoverOptions {
    DiscoverOptions {
        manifest_path: args.manifest_path.clone(),
        package: args.package.clone(),
        workspace: args.workspace,
        all: args.all,
        exclude: args.exclude.clone(),
        locked: args.locked,
        offline: args.offline,
    }
}

fn format_max_warnings(value: Option<usize>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "unlimited".to_string(),
    }
}

fn format_optional_rule_severity(value: Option<RuleSeverity>) -> String {
    match value {
        Some(value) => format_rule_severity(value).to_string(),
        None => "default".to_string(),
    }
}

fn format_optional_confidence(value: Option<Confidence>) -> String {
    match value {
        Some(value) => format_confidence(value).to_string(),
        None => "default".to_string(),
    }
}

fn format_rule_severity(value: RuleSeverity) -> &'static str {
    match value {
        RuleSeverity::Off => "off",
        RuleSeverity::Info => "info",
        RuleSeverity::Warn => "warn",
        RuleSeverity::Error => "error",
        RuleSeverity::Critical => "critical",
    }
}

fn format_confidence(value: Confidence) -> &'static str {
    match value {
        Confidence::Low => "low",
        Confidence::Medium => "medium",
        Confidence::High => "high",
    }
}

fn format_fail_on(value: FailOn) -> &'static str {
    match value {
        FailOn::Off => "off",
        FailOn::Info => "info",
        FailOn::Warn => "warn",
        FailOn::Error => "error",
        FailOn::Critical => "critical",
    }
}

fn github_action_template(subcommand: &str) -> String {
    format!(
        r#"name: {subcommand}

on:
  pull_request:
  push:
    branches: [main]

jobs:
  doctor:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      security-events: write
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - name: Install {subcommand}
        run: cargo install {subcommand} --locked
      - name: Run {subcommand}
        id: {subcommand}
        continue-on-error: true
        run: cargo {subcommand} check --profile ci --format sarif --output {subcommand}.sarif --github-annotations
      - name: Upload SARIF
        if: always() && hashFiles('{subcommand}.sarif') != ''
        uses: github/codeql-action/upload-sarif@v3
        with:
          sarif_file: {subcommand}.sarif
      - name: Fail on {subcommand} findings
        if: steps.{subcommand}.outcome == 'failure'
        run: exit 1
"#
    )
}

#[cfg(test)]
mod tests {
    use super::{check_options_from_scan_args, github_action_template, ProfileArg, ScanArgs};

    #[test]
    fn github_action_uploads_sarif_even_when_findings_fail_gate() {
        let workflow = github_action_template("axum-doctor");
        assert!(workflow.contains("security-events: write"));
        assert!(workflow.contains("continue-on-error: true"));
        assert!(workflow.contains("if: always() && hashFiles('axum-doctor.sarif') != ''"));
        assert!(workflow.contains("if: steps.axum-doctor.outcome == 'failure'"));
    }

    #[test]
    fn metadata_flags_are_copied_from_scan_args() {
        let options = check_options_from_scan_args(
            ScanArgs {
                manifest_path: None,
                package: None,
                workspace: false,
                all: false,
                exclude: Vec::new(),
                locked: true,
                offline: true,
                config: None,
                profile: Some(ProfileArg::Ci),
            },
            None,
            None,
        );

        assert!(options.locked);
        assert!(options.offline);
    }
}
