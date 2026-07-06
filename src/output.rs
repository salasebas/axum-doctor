use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::json;

use crate::config::OutputConfig;
use crate::model::{Diagnostic, DoctorReport, OutputFormat, RunStats, Severity};
use crate::report_schema::JsonReport;
use crate::rule::RuleMetadata;
use crate::rules::built_in_rules;
use crate::{DoctorError, DoctorResult};

/// Render a report in the requested format.
#[cfg(any(test, feature = "unstable-api"))]
pub fn render_report(report: &DoctorReport, format: OutputFormat) -> DoctorResult<String> {
    let output = OutputConfig {
        format,
        ..OutputConfig::default()
    };
    render_report_with_output_config(report, &output)
}

/// Render a report using resolved output configuration.
pub(crate) fn render_report_with_output_config(
    report: &DoctorReport,
    output: &OutputConfig,
) -> DoctorResult<String> {
    render_report_with_runtime_options(report, output, RenderOptions::default())
}

/// Human-only rendering controls that depend on runtime state, not config files.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RenderOptions {
    pub verbose: Option<VerboseMetrics>,
}

/// Basic timing and scan counters for verbose human output.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VerboseMetrics {
    pub stats: RunStats,
    pub elapsed: Duration,
}

/// Render a report using resolved output configuration and runtime options.
pub(crate) fn render_report_with_runtime_options(
    report: &DoctorReport,
    output: &OutputConfig,
    render_options: RenderOptions,
) -> DoctorResult<String> {
    match output.format {
        OutputFormat::Human => Ok(render_human(report, output, render_options)),
        OutputFormat::Json => {
            serde_json::to_string_pretty(&JsonReport::from(report)).map_err(|source| {
                DoctorError::Internal {
                    message: "failed to serialize JSON output".to_string(),
                    source: Some(source.to_string()),
                }
            })
        }
        OutputFormat::Sarif => render_sarif(report),
    }
}

/// Render GitHub workflow command annotations as an additional CI side channel.
pub(crate) fn render_github_annotations(report: &DoctorReport) -> String {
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

/// Render rule metadata as a SARIF rule catalog with no results.
pub fn render_rule_catalog_sarif<'a>(
    rules: impl IntoIterator<Item = &'a RuleMetadata>,
) -> DoctorResult<String> {
    let mut seen_rule_ids = BTreeSet::new();
    let rules = rules
        .into_iter()
        .filter(|metadata| seen_rule_ids.insert(metadata.id))
        .map(sarif_rule_from_metadata)
        .collect::<Vec<_>>();

    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "cargo-axum-doctor",
                    "version": crate::VERSION,
                    "informationUri": "https://github.com/salasebas/axum-doctor",
                    "rules": rules
                }
            },
            "results": []
        }]
    });

    serde_json::to_string_pretty(&sarif).map_err(|source| DoctorError::Internal {
        message: "failed to serialize SARIF rule catalog".to_string(),
        source: Some(source.to_string()),
    })
}

fn render_human(
    report: &DoctorReport,
    output_config: &OutputConfig,
    render_options: RenderOptions,
) -> String {
    let mut output = String::new();
    output.push_str(&format!("axum-doctor {}\n", report.tool.version));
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

fn append_human_summary(output: &mut String, report: &DoctorReport) {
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
            output.push_str(
                "hint: run cargo axum-doctor baseline --prune to remove stale baseline entries\n",
            );
        }
    }
}

fn append_verbose_metrics(output: &mut String, verbose: VerboseMetrics, report: &DoctorReport) {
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

fn render_sarif(report: &DoctorReport) -> DoctorResult<String> {
    let diagnostic_rule_ids = report
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.id.as_str())
        .collect::<BTreeSet<_>>();
    let registry = built_in_rules();
    let mut seen_rule_ids = BTreeSet::new();
    let mut rules = Vec::new();
    for rule in registry.rules() {
        if diagnostic_rule_ids.contains(rule.metadata.id) && seen_rule_ids.insert(rule.metadata.id)
        {
            rules.push(sarif_rule_from_metadata(&rule.metadata));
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
                    "axumDoctorFingerprint": diagnostic.fingerprint
                }
            })
        })
        .collect::<Vec<_>>();

    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": report.tool.name,
                    "version": report.tool.version,
                    "informationUri": "https://github.com/salasebas/axum-doctor",
                    "rules": rules
                }
            },
            "results": results
        }]
    });

    serde_json::to_string_pretty(&sarif).map_err(|source| DoctorError::Internal {
        message: "failed to serialize SARIF output".to_string(),
        source: Some(source.to_string()),
    })
}

fn sarif_rule_from_metadata(metadata: &RuleMetadata) -> serde_json::Value {
    json!({
        "id": metadata.id,
        "name": metadata.title,
        "shortDescription": { "text": metadata.title },
        "fullDescription": { "text": metadata.explanation },
        "help": { "text": metadata.remediation },
        "helpUri": metadata.docs_url()
    })
}

fn sarif_level(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "note",
        Severity::Warn => "warning",
        Severity::Error | Severity::Critical => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use crate::config::ColorChoice;
    use crate::model::{Category, Confidence, Diagnostic, FailOn, Profile, SourceSpan};

    #[test]
    fn render_human_hides_confidence_when_configured() -> Result<(), Box<dyn std::error::Error>> {
        let report = report_with_documented_diagnostic();
        let output = OutputConfig {
            format: OutputFormat::Human,
            color: ColorChoice::Auto,
            show_confidence: false,
            show_rule_docs: true,
        };

        let rendered = render_report_with_output_config(&report, &output)?;

        assert!(!rendered.contains("confidence:"));
        assert!(rendered.contains("docs: https://example.test/rules/AXDTEST"));
        Ok(())
    }

    #[test]
    fn render_human_hides_rule_docs_when_configured() -> Result<(), Box<dyn std::error::Error>> {
        let report = report_with_documented_diagnostic();
        let output = OutputConfig {
            format: OutputFormat::Human,
            color: ColorChoice::Auto,
            show_confidence: true,
            show_rule_docs: false,
        };

        let rendered = render_report_with_output_config(&report, &output)?;

        assert!(rendered.contains("confidence: Medium"));
        assert!(!rendered.contains("docs: https://example.test/rules/AXDTEST"));
        Ok(())
    }

    #[test]
    fn render_human_no_findings_has_summary_counts() -> Result<(), Box<dyn std::error::Error>> {
        let report = DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, Vec::new());
        let rendered = render_report_with_output_config(&report, &OutputConfig::default())?;

        assert!(rendered.contains("status: no findings"));
        assert!(rendered.contains("summary:\n"));
        assert!(rendered.contains("  critical: 0\n"));
        assert!(rendered.contains("  error: 0\n"));
        assert!(rendered.contains("  warning: 0\n"));
        assert!(rendered.contains("  info: 0\n"));
        Ok(())
    }

    #[test]
    fn render_human_filter_counts_include_stale_hint() -> Result<(), Box<dyn std::error::Error>> {
        let mut report = report_with_documented_diagnostic();
        report.summary.suppressed = 1;
        report.summary.baseline_ignored = 2;
        report.summary.baseline_stale = 3;

        let rendered = render_report_with_output_config(&report, &OutputConfig::default())?;

        assert!(rendered.contains("filtered:\n"));
        assert!(rendered.contains("  suppressed: 1\n"));
        assert!(rendered.contains("  baseline ignored: 2\n"));
        assert!(rendered.contains("  baseline stale: 3\n"));
        assert!(rendered.contains("baseline --prune"));
        Ok(())
    }

    #[test]
    fn render_human_verbose_metrics_use_stable_labels() -> Result<(), Box<dyn std::error::Error>> {
        let report = report_with_documented_diagnostic();
        let rendered = render_report_with_runtime_options(
            &report,
            &OutputConfig::default(),
            RenderOptions {
                verbose: Some(VerboseMetrics {
                    stats: RunStats {
                        packages_selected: 1,
                        source_files_scanned: 2,
                        routes_detected: 3,
                    },
                    elapsed: Duration::from_millis(12),
                }),
            },
        )?;

        assert!(rendered.contains("verbose:\n"));
        assert!(rendered.contains("  scan time: "));
        assert!(rendered.contains("  packages selected: 1\n"));
        assert!(rendered.contains("  source files scanned: 2\n"));
        assert!(rendered.contains("  routes detected: 3\n"));
        assert!(rendered.contains("  diagnostics emitted: 1\n"));
        Ok(())
    }

    #[test]
    fn github_annotations_escape_map_and_dedupe() {
        let first = Diagnostic::builder(
            "AXDTEST",
            "Title, with: chars",
            Category::Project,
            Severity::Error,
        )
        .span(SourceSpan::new("src/main.rs", 7, 3))
        .message("message with 100%, comma, colon:\nand carriage\rreturn")
        .fingerprint("same-fingerprint")
        .build();
        let duplicate =
            Diagnostic::builder("AXDTEST", "Duplicate", Category::Project, Severity::Warn)
                .message("duplicate should not render")
                .fingerprint("same-fingerprint")
                .build();
        let notice = Diagnostic::builder("AXDINFO", "Info", Category::Project, Severity::Info)
            .message("heads up")
            .fingerprint("info-fingerprint")
            .build();
        let report = DoctorReport::new(
            "/workspace",
            Profile::Prod,
            FailOn::Error,
            vec![first, duplicate, notice],
        );

        let rendered = render_github_annotations(&report);

        assert_eq!(rendered.lines().count(), 2);
        assert!(rendered.contains(
            "::error file=src/main.rs,line=7,col=3,title=AXDTEST Title%2C with%3A chars::"
        ));
        assert!(rendered.contains("100%25%2C comma%2C colon%3A%0Aand carriage%0Dreturn"));
        assert!(rendered.contains("::notice title=AXDINFO Info::heads up"));
        assert!(!rendered.contains("duplicate should not render"));
    }

    fn report_with_documented_diagnostic() -> DoctorReport {
        let diagnostic = Diagnostic::builder(
            "AXDTEST",
            "Example diagnostic",
            Category::Project,
            Severity::Warn,
        )
        .confidence(Confidence::Medium)
        .message("Example message")
        .docs_url("https://example.test/rules/AXDTEST")
        .build();
        DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, vec![diagnostic])
    }
}
