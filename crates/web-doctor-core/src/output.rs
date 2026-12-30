use std::collections::BTreeSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Diagnostic, DoctorReport, JsonReport, OutputFormat, RuleMetadata, RunStats, Severity, Tool,
};

/// Output configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    /// The caller selects the renderer based on this format.
    pub format: OutputFormat,
    /// Reserved for callers that support colored output. Core renderers emit plain text.
    pub color: ColorChoice,
    pub show_confidence: bool,
    pub show_rule_docs: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            format: OutputFormat::Human,
            color: ColorChoice::Auto,
            show_confidence: true,
            show_rule_docs: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ColorChoice {
    Always,
    #[default]
    Auto,
    Never,
}

/// Human-only rendering controls that depend on runtime state, not config files.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderOptions {
    pub verbose: Option<VerboseMetrics>,
}

/// Basic timing and scan counters for verbose human output.
#[derive(Debug, Clone, Copy)]
pub struct VerboseMetrics {
    pub stats: RunStats,
    pub elapsed: Duration,
}

/// Serialize the public JSON schema, including scan mode and optional diff metadata.
pub fn render_json<T: Tool>(report: &DoctorReport<T>) -> serde_json::Result<String> {
    serde_json::to_string_pretty(&JsonReport::from(report))
}

/// Render GitHub workflow command annotations as an additional CI side channel.
pub fn render_github_annotations<T>(report: &DoctorReport<T>) -> String {
    let mut seen_fingerprints = BTreeSet::new();
    let mut output = String::new();

    for diagnostic in &report.diagnostics {
        if !seen_fingerprints.insert(diagnostic.fingerprint.as_str()) {
            continue;
        }
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&render_github_annotation(diagnostic));
    }

    output
}

/// Render the rule catalog with the framework's execution mode labels.
pub fn render_rule_catalog_json<'a, M: std::fmt::Display + 'a>(
    rules: impl IntoIterator<Item = &'a RuleMetadata<M>>,
) -> serde_json::Result<String> {
    serde_json::to_string_pretty(&rules.into_iter().map(rule_json).collect::<Vec<_>>())
}

/// Render one rule in the same format as a JSON catalog entry.
pub fn render_rule_json<M: std::fmt::Display>(
    rule: &RuleMetadata<M>,
) -> serde_json::Result<String> {
    serde_json::to_string_pretty(&rule_json(rule))
}

fn rule_json<M: std::fmt::Display>(rule: &RuleMetadata<M>) -> serde_json::Value {
    json!({
        "id": rule.id,
        "title": rule.title,
        "category": rule.category.as_str(),
        "enabled_by_default": rule.enabled_by_default,
        "default_severity": rule.default_severity.as_str(),
        "default_confidence": rule.default_confidence,
        "execution_mode": rule.execution_mode.to_string(),
        "tags": rule.tags,
        "docs": {
            "kind": rule.docs.kind(),
            "path": rule.required_docs_path(),
            "url": rule.docs_url(),
            "missing_reason": rule.docs_missing_reason(),
        },
        "explanation": rule.explanation,
        "remediation": rule.remediation,
    })
}

/// Render rule metadata as a SARIF rule catalog with no results.
pub fn render_rule_catalog_sarif<'a, T: Tool, M: 'a>(
    rules: impl IntoIterator<Item = &'a RuleMetadata<M>>,
) -> serde_json::Result<String> {
    let mut seen_rule_ids = BTreeSet::new();
    let rules = rules
        .into_iter()
        .filter(|metadata| seen_rule_ids.insert(metadata.id))
        .map(sarif_rule_from_metadata)
        .collect::<Vec<_>>();

    sarif_document::<T>(T::NAME, T::VERSION, rules, Vec::new())
}

/// Render a human-readable report with optional scan counters and timing.
#[must_use]
pub fn render_human<T: Tool>(
    report: &DoctorReport<T>,
    output_config: &OutputConfig,
    render_options: RenderOptions,
) -> String {
    let mut output = String::new();
    output.push_str(&format!("{} {}\n", T::DISPLAY_NAME, report.tool.version));
    output.push_str(&format!("workspace: {}\n", report.workspace_root));
    output.push_str(&format!("profile: {}\n\n", report.profile.as_str()));

    if report.diagnostics.is_empty() {
        output.push_str("status: no findings\n\n");
    } else {
        for diagnostic in &report.diagnostics {
            output.push_str(&format!(
                "{}[{}] {}\n",
                diagnostic.severity.as_str(),
                diagnostic.id,
                diagnostic.title
            ));
            if let Some(span) = &diagnostic.span {
                output.push_str(&format!(
                    "  --> {}:{}:{}\n",
                    span.file, span.line, span.column
                ));
            }
            output.push_str(&format!("   = {}\n", diagnostic.message));
            if output_config.show_confidence {
                output.push_str(&format!("   = confidence: {:?}\n", diagnostic.confidence));
            }
            for evidence in &diagnostic.evidence {
                output.push_str(&format!(
                    "   = evidence({}): {}\n",
                    evidence.kind, evidence.value
                ));
            }
            for help in &diagnostic.help {
                output.push_str(&format!("   = help: {help}\n"));
            }
            if let Some(fix) = &diagnostic.suggested_fix {
                output.push_str(&format!("   = suggested fix: {fix}\n"));
            }
            if let Some(docs_url) = &diagnostic.docs_url {
                if output_config.show_rule_docs {
                    output.push_str(&format!("   = docs: {docs_url}\n"));
                }
            }
            output.push('\n');
        }
    }

    append_human_summary(&mut output, report);
    if let Some(verbose) = render_options.verbose {
        output.push('\n');
        append_verbose_metrics(&mut output, verbose, report);
    }
    output
}

fn append_human_summary<T: Tool>(output: &mut String, report: &DoctorReport<T>) {
    output.push_str("summary:\n");
    output.push_str(&format!("  critical: {}\n", report.summary.critical));
    output.push_str(&format!("  error: {}\n", report.summary.error));
    output.push_str(&format!("  warning: {}\n", report.summary.warn));
    output.push_str(&format!("  info: {}\n", report.summary.info));

    if report.summary.suppressed > 0
        || report.summary.baseline_ignored > 0
        || report.summary.baseline_stale > 0
    {
        output.push_str("filtered:\n");
        output.push_str(&format!("  suppressed: {}\n", report.summary.suppressed));
        output.push_str(&format!(
            "  baseline ignored: {}\n",
            report.summary.baseline_ignored
        ));
        output.push_str(&format!(
            "  baseline stale: {}\n",
            report.summary.baseline_stale
        ));
        if report.summary.baseline_stale > 0 {
            output.push_str(&format!(
                "hint: run {} to remove stale baseline entries\n",
                T::PRUNE_COMMAND
            ));
        }
    }
}

fn append_verbose_metrics<T>(
    output: &mut String,
    verbose: VerboseMetrics,
    report: &DoctorReport<T>,
) {
    output.push_str("verbose:\n");
    output.push_str(&format!(
        "  scan time: {}\n",
        format_duration(verbose.elapsed)
    ));
    output.push_str(&format!(
        "  packages selected: {}\n",
        verbose.stats.packages_selected
    ));
    output.push_str(&format!(
        "  source files scanned: {}\n",
        verbose.stats.source_files_scanned
    ));
    output.push_str(&format!(
        "  routes detected: {}\n",
        verbose.stats.routes_detected
    ));
    output.push_str(&format!(
        "  diagnostics emitted: {}\n",
        report.diagnostics.len()
    ));
    output.push_str(&format!(
        "  diagnostics suppressed: {}\n",
        report.summary.suppressed
    ));
    output.push_str(&format!(
        "  baseline ignored: {}\n",
        report.summary.baseline_ignored
    ));
    output.push_str(&format!(
        "  baseline stale: {}\n",
        report.summary.baseline_stale
    ));
}

fn format_duration(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis == 0 {
        "<1ms".to_string()
    } else {
        format!("{millis}ms")
    }
}

fn render_github_annotation(diagnostic: &Diagnostic) -> String {
    let mut properties = Vec::new();
    if let Some(span) = &diagnostic.span {
        properties.push(format!(
            "file={}",
            escape_github_command(span.file.as_str())
        ));
        properties.push(format!("line={}", span.line));
        properties.push(format!("col={}", span.column));
    }
    properties.push(format!(
        "title={}",
        escape_github_command(&format!("{} {}", diagnostic.id, diagnostic.title))
    ));

    let properties = if properties.is_empty() {
        String::new()
    } else {
        format!(" {}", properties.join(","))
    };
    format!(
        "::{}{}::{}",
        github_annotation_level(diagnostic.severity),
        properties,
        escape_github_command(&diagnostic.message)
    )
}

fn github_annotation_level(severity: Severity) -> &'static str {
    match severity {
        Severity::Critical | Severity::Error => "error",
        Severity::Warn => "warning",
        Severity::Info => "notice",
    }
}

fn escape_github_command(value: &str) -> String {
    let mut escaped = String::new();
    for character in value.chars() {
        match character {
            '%' => escaped.push_str("%25"),
            '\r' => escaped.push_str("%0D"),
            '\n' => escaped.push_str("%0A"),
            ',' => escaped.push_str("%2C"),
            ':' => escaped.push_str("%3A"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Render findings with the matching rule descriptions in catalog order.
pub fn render_sarif<'a, T: Tool, M: 'a>(
    report: &DoctorReport<T>,
    catalog: impl IntoIterator<Item = &'a RuleMetadata<M>>,
) -> serde_json::Result<String> {
    let diagnostic_rule_ids = report
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut seen_rule_ids = BTreeSet::new();
    let mut rules = Vec::new();
    for metadata in catalog {
        if diagnostic_rule_ids.contains(metadata.id) && seen_rule_ids.insert(metadata.id) {
            rules.push(sarif_rule_from_metadata(metadata));
        }
    }
    for diagnostic in &report.diagnostics {
        if seen_rule_ids.insert(diagnostic.id.as_str()) {
            rules.push(json!({
                "id": diagnostic.id,
                "name": diagnostic.title,
                "shortDescription": { "text": diagnostic.title },
                "help": { "text": diagnostic.help.join("\n") }
            }));
        }
    }

    let results = report
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let location = diagnostic.span.as_ref().map(|span| {
                let range = diagnostic.range.as_ref();
                json!({
                    "physicalLocation": {
                        "artifactLocation": { "uri": span.file.to_string() },
                        "region": {
                            "startLine": span.line,
                            "startColumn": span.column,
                            "endLine": range.map_or(span.line, |range| range.end.line),
                            "endColumn": range
                                .map_or(span.column.saturating_add(1), |range| range.end.column)
                        }
                    }
                })
            });
            json!({
                "ruleId": diagnostic.id,
                "level": sarif_level(diagnostic.severity),
                "message": { "text": diagnostic.message },
                "locations": location.into_iter().collect::<Vec<_>>(),
                "partialFingerprints": {
                    (T::FINGERPRINT_KEY): diagnostic.fingerprint
                }
            })
        })
        .collect::<Vec<_>>();

    sarif_document::<T>(&report.tool.name, &report.tool.version, rules, results)
}

fn sarif_document<T: Tool>(
    name: &str,
    version: &str,
    rules: Vec<serde_json::Value>,
    results: Vec<serde_json::Value>,
) -> serde_json::Result<String> {
    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": name,
                    "version": version,
                    "informationUri": T::INFORMATION_URI,
                    "rules": rules
                }
            },
            "results": results
        }]
    });

    serde_json::to_string_pretty(&sarif)
}

fn sarif_rule_from_metadata<M>(metadata: &RuleMetadata<M>) -> serde_json::Value {
    let mut descriptor = json!({
        "id": metadata.id,
        "name": metadata.title,
        "defaultConfiguration": { "enabled": metadata.enabled_by_default },
        "shortDescription": { "text": metadata.title },
        "fullDescription": { "text": metadata.explanation },
        "help": { "text": metadata.remediation }
    });
    if let Some(url) = metadata.docs_url() {
        descriptor["helpUri"] = url.into();
    }
    descriptor
}

fn sarif_level(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "note",
        Severity::Warn => "warning",
        Severity::Error | Severity::Critical => "error",
    }
}
