pub use web_doctor_core::{
    JsonDiagnostic, JsonDiffMetadata, JsonReport, JsonScanMode, JsonSummary, JsonTool,
};

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::model::{
        Category, Diagnostic, DoctorReport, FailOn, OutputFormat, Profile, Severity,
    };

    #[test]
    fn empty_report_has_stable_shape() -> Result<(), Box<dyn std::error::Error>> {
        let report = DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, Vec::new());
        let value: Value = serde_json::to_value(JsonReport::from(&report))?;

        assert_eq!(value["version"].as_str(), Some("1"));
        assert_eq!(value["mode"].as_str(), Some("check"));
        assert!(value["diff"].is_null());
        assert_eq!(value["workspace_root"].as_str(), Some("/workspace"));
        assert_eq!(value["diagnostics"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["summary"]["error"].as_u64(), Some(0));
        assert_eq!(value["tool"]["name"].as_str(), Some("cargo-axum-doctor"));
        Ok(())
    }

    #[test]
    fn json_output_does_not_expose_internal_source_text() -> Result<(), Box<dyn std::error::Error>>
    {
        let diagnostic = Diagnostic::builder(
            "AXDTEST",
            "Example diagnostic",
            Category::Project,
            Severity::Info,
        )
        .message("Example message")
        .evidence("fact", "safe evidence")
        .build();
        let report = DoctorReport::new("/workspace", Profile::Dev, FailOn::Off, vec![diagnostic]);
        let text = crate::output::render_report(&report, OutputFormat::Json)?;

        assert!(!text.contains("source_index"));
        assert!(!text.contains("fn main"));
        assert!(text.contains("safe evidence"));
        Ok(())
    }
}
