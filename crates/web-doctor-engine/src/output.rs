use web_doctor_core::{DoctorReport, OutputConfig, OutputFormat, RenderOptions, Tool};

use crate::catalog::RuleMetadata;
use crate::{DoctorError, DoctorResult};

/// Render a report using resolved output configuration and runtime options.
pub(crate) fn render_report<T: Tool>(
    report: &DoctorReport<T>,
    rules: &[RuleMetadata],
    output: &OutputConfig,
    options: RenderOptions,
) -> DoctorResult<String> {
    match output.format {
        OutputFormat::Human => Ok(web_doctor_core::render_human(report, output, options)),
        OutputFormat::Json => {
            web_doctor_core::render_json(report).map_err(serialization_error("JSON output"))
        }
        OutputFormat::Sarif => web_doctor_core::render_sarif(report, rules)
            .map_err(serialization_error("SARIF output")),
    }
}

pub(crate) fn serialization_error(
    what: &'static str,
) -> impl FnOnce(serde_json::Error) -> DoctorError {
    move |source| DoctorError::Internal {
        message: format!("failed to serialize {what}"),
        source: Some(source.to_string()),
    }
}
