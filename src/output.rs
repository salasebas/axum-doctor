use std::collections::BTreeSet;

use serde_json::json;

use crate::config::OutputConfig;
use crate::model::{DoctorReport, OutputFormat, Severity};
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
    match output.format {
        OutputFormat::Human => Ok(render_human(report, output)),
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

fn render_human(report: &DoctorReport, output_config: &OutputConfig) -> String {
    let mut output = String::new();
    output.push_str(&format!("axum-doctor {}\n", report.tool.version));
    output.push_str(&format!("workspace: {}\n", report.workspace_root));
    output.push_str(&format!("profile: {}\n\n", report.profile.as_str()));

    if report.diagnostics.is_empty() {
        output.push_str("summary: no findings\n");
        if report.summary.suppressed > 0
            || report.summary.baseline_ignored > 0
            || report.summary.baseline_stale > 0
        {
            output.push_str(&format!(
                "filtered: {} suppressed, {} baseline ignored, {} baseline stale\n",
                report.summary.suppressed,
                report.summary.baseline_ignored,
                report.summary.baseline_stale
            ));
        }
        return output;
    }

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

    output.push_str(&format!(
        "summary: {} critical, {} error, {} warning, {} info",
        report.summary.critical, report.summary.error, report.summary.warn, report.summary.info
    ));
    if report.summary.suppressed > 0
        || report.summary.baseline_ignored > 0
        || report.summary.baseline_stale > 0
    {
        output.push_str(&format!(
            " ({} suppressed, {} baseline ignored, {} baseline stale)",
            report.summary.suppressed,
            report.summary.baseline_ignored,
            report.summary.baseline_stale
        ));
    }
    output.push('\n');
    output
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
    use crate::config::ColorChoice;
    use crate::model::{Category, Confidence, Diagnostic, FailOn, Profile};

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
