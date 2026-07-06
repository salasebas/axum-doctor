use std::fs;
use std::process::ExitCode;

use camino::Utf8PathBuf;
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::baseline::write_baseline;
use crate::config::{default_config_toml, DoctorConfig};
use crate::model::{OutputFormat, Profile};
use crate::output::{render_report, render_rule_catalog_sarif};
use crate::rules::built_in_rules;
use crate::runner::{build_project_snapshot, run, CheckOptions};
use crate::workspace::{discover_workspace, DiscoverOptions};
use crate::{DoctorError, DoctorResult};

/// Axum production-readiness checker.
#[derive(Debug, Parser)]
#[command(name = "cargo-axum-doctor")]
#[command(bin_name = "cargo axum-doctor")]
#[command(version)]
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
    /// Create a minimal axum-doctor.toml.
    Init(InitArgs),
    /// Explain a rule offline.
    Explain(ExplainArgs),
    /// List built-in rules.
    Rules(RulesArgs),
    /// Manage a baseline file.
    Baseline(BaselineArgs),
    /// Inspect what axum-doctor inferred.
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
    /// Baseline JSON file.
    #[arg(long)]
    baseline: Option<Utf8PathBuf>,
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
    /// Path to axum-doctor.toml.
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
    /// Path to write. Defaults to axum-doctor.toml.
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
struct BaselineArgs {
    /// Write a baseline from the current findings.
    #[arg(long)]
    write: bool,
    /// Path to baseline JSON.
    #[arg(long, default_value = "axum-doctor-baseline.json")]
    output: Utf8PathBuf,
    #[command(flatten)]
    check: ScanArgs,
}

#[derive(Debug, Args)]
struct InspectArgs {
    #[command(subcommand)]
    command: InspectCommand,
}

#[derive(Debug, Subcommand)]
enum InspectCommand {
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
    let args = normalized_args();
    let cli = Cli::parse_from(args);
    match run_command(cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(error.exit_code())
        }
    }
}

fn normalized_args() -> Vec<String> {
    let mut args = std::env::args().collect::<Vec<_>>();
    if args.get(1).map(|arg| arg == "axum-doctor").unwrap_or(false) {
        args.remove(1);
    }
    args
}

fn run_command(cli: Cli) -> DoctorResult<ExitCode> {
    match cli.command {
        Some(Command::Check(args)) => run_check(args),
        Some(Command::Init(args)) => run_init(args),
        Some(Command::Explain(args)) => run_explain(args),
        Some(Command::Rules(args)) => run_rules(args),
        Some(Command::Baseline(args)) => run_baseline(args),
        Some(Command::Inspect(args)) => run_inspect(args),
        Some(Command::Ci(mut args)) => {
            args.scan.profile = Some(ProfileArg::Ci);
            args.scan.locked = true;
            run_check(args)
        }
        None => run_check(cli.default_check),
    }
}

fn run_check(args: CheckArgs) -> DoctorResult<ExitCode> {
    let format = args.format.map(OutputFormat::from);
    let options = check_options_from_scan_args(args.scan, format, args.baseline);
    let report = run(&options)?;
    let rendered = render_report(&report, format.unwrap_or(OutputFormat::Human))?;
    if let Some(output) = args.output {
        fs::write(&output, format!("{rendered}\n")).map_err(|source| DoctorError::Io {
            message: format!("failed to write output `{output}`"),
            source: source.to_string(),
        })?;
    } else {
        println!("{rendered}");
    }

    if report.has_failures(report.fail_on) {
        Ok(ExitCode::from(1))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn run_init(args: InitArgs) -> DoctorResult<ExitCode> {
    let discover_options = DiscoverOptions::default();
    let (workspace, _) = discover_workspace(&discover_options)?;
    let path = args
        .config
        .unwrap_or_else(|| workspace.root.join("axum-doctor.toml"));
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
        let workflow = workspace.root.join(".github/workflows/axum-doctor.yml");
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
        fs::write(&workflow, github_action_template()).map_err(|source| DoctorError::Io {
            message: format!("failed to write workflow `{workflow}`"),
            source: source.to_string(),
        })?;
        println!("wrote {workflow}");
    }
    Ok(ExitCode::SUCCESS)
}

fn run_explain(args: ExplainArgs) -> DoctorResult<ExitCode> {
    let registry = built_in_rules();
    let Some(rule) = registry.find(&args.rule_id) else {
        return Err(DoctorError::Cli {
            message: format!("unknown rule `{}`", args.rule_id),
        });
    };
    let metadata = &rule.metadata;
    println!("Rule: {}", metadata.id);
    println!("Title: {}", metadata.title);
    println!("Category: {}", metadata.category.as_str());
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

fn run_rules(args: RulesArgs) -> DoctorResult<ExitCode> {
    let registry = built_in_rules();
    let rules = registry
        .rules()
        .iter()
        .filter(|rule| match args.category.as_ref() {
            Some(category) => rule
                .metadata
                .category
                .as_str()
                .eq_ignore_ascii_case(category),
            None => true,
        })
        .collect::<Vec<_>>();

    match OutputFormat::from(args.format) {
        OutputFormat::Human => {
            for rule in rules {
                println!(
                    "{}\t{}\t{}\t{}",
                    rule.metadata.id,
                    rule.metadata.category.as_str(),
                    rule.metadata.default_severity.as_str(),
                    rule.metadata.title
                );
            }
        }
        OutputFormat::Json => {
            let value = rules
                .iter()
                .map(|rule| {
                    serde_json::json!({
                        "id": rule.metadata.id,
                        "title": rule.metadata.title,
                        "category": rule.metadata.category.as_str(),
                        "default_severity": rule.metadata.default_severity.as_str(),
                        "default_confidence": format!("{:?}", rule.metadata.default_confidence).to_ascii_lowercase(),
                        "execution_mode": rule.metadata.execution_mode.as_str(),
                        "tags": rule.metadata.tags,
                        "docs": {
                            "kind": rule.metadata.docs.kind(),
                            "path": rule.metadata.required_docs_path(),
                            "url": rule.metadata.docs_url(),
                            "missing_reason": rule.metadata.docs_missing_reason(),
                        },
                        "explanation": rule.metadata.explanation,
                        "remediation": rule.metadata.remediation,
                    })
                })
                .collect::<Vec<_>>();
            let text =
                serde_json::to_string_pretty(&value).map_err(|source| DoctorError::Internal {
                    message: "failed to serialize rules".to_string(),
                    source: Some(source.to_string()),
                })?;
            println!("{text}");
        }
        OutputFormat::Sarif => {
            let text = render_rule_catalog_sarif(rules.iter().map(|rule| &rule.metadata))?;
            println!("{text}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_baseline(args: BaselineArgs) -> DoctorResult<ExitCode> {
    if !args.write {
        return Err(DoctorError::Cli {
            message: "baseline currently requires --write".to_string(),
        });
    }
    let check_options = check_options_from_scan_args(args.check, None, None);
    let report = run(&check_options)?;
    let output = if args.output.is_absolute() {
        args.output
    } else {
        report.workspace_root.join(&args.output)
    };
    write_baseline(&output, &report.diagnostics)?;
    println!(
        "wrote {} with {} findings",
        output,
        report.diagnostics.len()
    );
    Ok(ExitCode::SUCCESS)
}

fn run_inspect(args: InspectArgs) -> DoctorResult<ExitCode> {
    match args.command {
        InspectCommand::Routes(check) => inspect_routes(check),
        InspectCommand::Modules(check) => inspect_modules(check),
        InspectCommand::Deps(check) => inspect_deps(check),
        InspectCommand::PublicApi => inspect_public_api(),
    }
}

fn inspect_routes(args: ScanArgs) -> DoctorResult<ExitCode> {
    let options = check_options_from_scan_args(args, None, None);
    let (snapshot, _) = build_project_snapshot(&options)?;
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

fn inspect_modules(args: ScanArgs) -> DoctorResult<ExitCode> {
    let options = check_options_from_scan_args(args, None, None);
    let (snapshot, _) = build_project_snapshot(&options)?;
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
    if values.is_empty() {
        "[]".to_string()
    } else {
        format!("[{}]", values.join(", "))
    }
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
    let (snapshot, _) = build_project_snapshot(&options)?;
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
        overlays: Vec::new(),
    }
}

/// Load config for tests and future subcommands.
#[allow(dead_code)]
pub fn load_config_for_workspace(root: &camino::Utf8Path) -> DoctorResult<DoctorConfig> {
    DoctorConfig::load(root, None, None, None)
}

fn github_action_template() -> &'static str {
    r#"name: axum-doctor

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
      - name: Install axum-doctor
        run: cargo install axum-doctor --locked
      - name: Run axum-doctor
        id: axum-doctor
        continue-on-error: true
        run: cargo axum-doctor check --profile ci --format sarif --output axum-doctor.sarif
      - name: Upload SARIF
        if: always() && hashFiles('axum-doctor.sarif') != ''
        uses: github/codeql-action/upload-sarif@v3
        with:
          sarif_file: axum-doctor.sarif
      - name: Fail on axum-doctor findings
        if: steps.axum-doctor.outcome == 'failure'
        run: exit 1
"#
}

#[cfg(test)]
mod tests {
    use super::{check_options_from_scan_args, github_action_template, ProfileArg, ScanArgs};

    #[test]
    fn github_action_uploads_sarif_even_when_findings_fail_gate() {
        let workflow = github_action_template();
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
