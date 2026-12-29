use crate::config::OutputConfig;
#[cfg(any(test, feature = "unstable-api"))]
use crate::model::DoctorReport;
use crate::model::OutputFormat;
use crate::rule::RuleMetadata;
use crate::rules::built_in_rules;
use crate::{DoctorError, DoctorResult};
use web_doctor_core::Tool;
pub(crate) use web_doctor_core::{render_github_annotations, RenderOptions, VerboseMetrics};

/// Render a report in the requested format.
#[cfg(any(test, feature = "unstable-api"))]
pub fn render_report(report: &DoctorReport, format: OutputFormat) -> DoctorResult<String> {
    let output = OutputConfig {
        format,
        ..OutputConfig::default()
    };
    render_report_with_output_config(report, &output)
}

#[cfg(any(test, feature = "unstable-api"))]
pub(crate) fn render_report_with_output_config(
    report: &DoctorReport,
    output: &OutputConfig,
) -> DoctorResult<String> {
    render_report_with_runtime_options(report, output, RenderOptions::default())
}

/// Render a report using resolved output configuration and runtime options.
pub(crate) fn render_report_with_runtime_options<T: Tool>(
    report: &web_doctor_core::DoctorReport<T>,
    output: &OutputConfig,
    render_options: RenderOptions,
) -> DoctorResult<String> {
    match output.format {
        OutputFormat::Human => Ok(web_doctor_core::render_human(
            report,
            output,
            render_options,
        )),
        OutputFormat::Json => {
            web_doctor_core::render_json(report).map_err(|source| DoctorError::Internal {
                message: "failed to serialize JSON output".to_string(),
                source: Some(source.to_string()),
            })
        }
        OutputFormat::Sarif => {
            let registry = built_in_rules();
            web_doctor_core::render_sarif(report, registry.rules()).map_err(|source| {
                DoctorError::Internal {
                    message: "failed to serialize SARIF output".to_string(),
                    source: Some(source.to_string()),
                }
            })
        }
    }
}

pub(crate) fn render_rule_catalog_sarif<'a, T: Tool>(
    rules: impl IntoIterator<Item = &'a RuleMetadata>,
) -> DoctorResult<String> {
    web_doctor_core::render_rule_catalog_sarif::<T, _>(rules).map_err(|source| {
        DoctorError::Internal {
            message: "failed to serialize SARIF rule catalog".to_string(),
            source: Some(source.to_string()),
        }
    })
}
