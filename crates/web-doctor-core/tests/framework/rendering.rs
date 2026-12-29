use super::ExampleDoctor;
use camino::Utf8PathBuf;
use serde_json::Value;
use std::time::Duration;
use web_doctor_core::{
    render_github_annotations, render_human, Category, ColorChoice, Confidence, Diagnostic,
    DiffMetadata, FailOn, JsonReport, OutputConfig, OutputFormat, Profile, RenderOptions, RunStats,
    Severity, SourceRange, SourceSpan, VerboseMetrics,
};

type DoctorReport = web_doctor_core::DoctorReport<ExampleDoctor>;

#[test]
fn one_diagnostic_has_public_fields() -> Result<(), Box<dyn std::error::Error>> {
    let diagnostic = Diagnostic::builder(
        "WEBTEST",
        "Example diagnostic",
        Category::Project,
        Severity::Warn,
    )
    .confidence(Confidence::Medium)
    .span(SourceSpan::new("src/main.rs", 7, 3))
    .message("Example message")
    .evidence("source", "structured fact")
    .help("Fix the example")
    .tag("project")
    .build();
    let report = DoctorReport::new("/workspace", Profile::Ci, FailOn::Warn, vec![diagnostic]);
    let value: Value = serde_json::to_value(JsonReport::from(&report))?;
    let diagnostics = value["diagnostics"]
        .as_array()
        .ok_or("diagnostics should be an array")?;
    let first = diagnostics.first().ok_or("one diagnostic should exist")?;

    assert_eq!(first["id"].as_str(), Some("WEBTEST"));
    assert_eq!(first["severity"].as_str(), Some("warn"));
    assert_eq!(first["confidence"].as_str(), Some("medium"));
    assert_eq!(first["span"]["file"].as_str(), Some("src/main.rs"));
    assert_eq!(first["range"]["file"].as_str(), Some("src/main.rs"));
    assert_eq!(first["range"]["start"]["line"].as_u64(), Some(7));
    assert_eq!(first["range"]["start"]["column"].as_u64(), Some(3));
    assert_eq!(first["range"]["end"]["line"].as_u64(), Some(7));
    assert_eq!(first["range"]["end"]["column"].as_u64(), Some(4));
    assert_eq!(first["range"]["fact"].as_str(), Some("diagnostic-span"));
    assert_eq!(first["evidence"][0]["kind"].as_str(), Some("source"));
    Ok(())
}

#[test]
fn summary_preserves_filter_counts() -> Result<(), Box<dyn std::error::Error>> {
    let mut report = DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, Vec::new());
    report.summary.suppressed = 2;
    report.summary.baseline_ignored = 3;
    report.summary.baseline_stale = 4;

    let value: Value = serde_json::to_value(JsonReport::from(&report))?;
    assert_eq!(value["summary"]["suppressed"].as_u64(), Some(2));
    assert_eq!(value["summary"]["baseline_ignored"].as_u64(), Some(3));
    assert_eq!(value["summary"]["baseline_stale"].as_u64(), Some(4));
    Ok(())
}

#[test]
fn introduced_only_report_populates_diff() -> Result<(), Box<dyn std::error::Error>> {
    let diagnostic = Diagnostic::builder(
        "WEBTEST",
        "Example diagnostic",
        Category::Project,
        Severity::Warn,
    )
    .message("Example message")
    .fingerprint("new-fingerprint")
    .build();
    let mut report = DoctorReport::new("/workspace", Profile::Ci, FailOn::Warn, vec![diagnostic]);
    report.mark_introduced_only(DiffMetadata {
        base: Some("base-report.json".to_string()),
        head: None,
        changed_files: vec![Utf8PathBuf::from("src/main.rs")],
        changed_ranges: vec![SourceRange::new("src/main.rs", 3, 1, 7, 1, None)],
        base_diagnostic_count: 4,
        current_diagnostic_count: 5,
        introduced_diagnostic_count: 1,
        unchanged_diagnostic_count: 4,
        scoped_out_diagnostic_count: 0,
    });

    let value: Value = serde_json::to_value(JsonReport::from(&report))?;

    assert_eq!(value["mode"].as_str(), Some("introduced-only"));
    assert_eq!(value["diff"]["base"].as_str(), Some("base-report.json"));
    assert_eq!(
        value["diff"]["changed_files"][0].as_str(),
        Some("src/main.rs")
    );
    assert_eq!(
        value["diff"]["introduced_diagnostic_count"].as_u64(),
        Some(1)
    );
    assert_eq!(
        value["diagnostics"][0]["fingerprint"].as_str(),
        Some("new-fingerprint")
    );
    Ok(())
}

#[test]
fn editor_report_uses_editor_mode_without_diff() -> Result<(), Box<dyn std::error::Error>> {
    let diagnostic = Diagnostic::builder(
        "WEBEDITOR",
        "Editor diagnostic",
        Category::Project,
        Severity::Warn,
    )
    .message("Example editor message")
    .build();
    let mut report = DoctorReport::new("/workspace", Profile::Dev, FailOn::Off, vec![diagnostic]);
    report.mark_editor();

    let value: Value = serde_json::to_value(JsonReport::from(&report))?;

    assert_eq!(value["mode"].as_str(), Some("editor"));
    assert!(value["diff"].is_null());
    assert_eq!(value["diagnostics"][0]["id"].as_str(), Some("WEBEDITOR"));
    Ok(())
}

#[test]
fn render_human_hides_confidence_when_configured() {
    let report = report_with_documented_diagnostic();
    let output = OutputConfig {
        format: OutputFormat::Human,
        color: ColorChoice::Auto,
        show_confidence: false,
        show_rule_docs: true,
    };

    let rendered = render_human(&report, &output, RenderOptions::default());

    assert!(!rendered.contains("confidence:"));
    assert!(rendered.contains("docs: https://example.test/rules/WEBTEST"));
}

#[test]
fn render_human_hides_rule_docs_when_configured() {
    let report = report_with_documented_diagnostic();
    let output = OutputConfig {
        format: OutputFormat::Human,
        color: ColorChoice::Auto,
        show_confidence: true,
        show_rule_docs: false,
    };

    let rendered = render_human(&report, &output, RenderOptions::default());

    assert!(rendered.contains("confidence: Medium"));
    assert!(!rendered.contains("docs: https://example.test/rules/WEBTEST"));
}

#[test]
fn render_human_no_findings_has_summary_counts() {
    let report = DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, Vec::new());
    let rendered = render_human(&report, &OutputConfig::default(), RenderOptions::default());

    assert!(rendered.contains("status: no findings"));
    assert!(rendered.contains("summary:\n"));
    assert!(rendered.contains("  critical: 0\n"));
    assert!(rendered.contains("  error: 0\n"));
    assert!(rendered.contains("  warning: 0\n"));
    assert!(rendered.contains("  info: 0\n"));
}

#[test]
fn render_human_filter_counts_include_stale_hint() {
    let mut report = report_with_documented_diagnostic();
    report.summary.suppressed = 1;
    report.summary.baseline_ignored = 2;
    report.summary.baseline_stale = 3;

    let rendered = render_human(&report, &OutputConfig::default(), RenderOptions::default());

    assert!(rendered.contains("filtered:\n"));
    assert!(rendered.contains("  suppressed: 1\n"));
    assert!(rendered.contains("  baseline ignored: 2\n"));
    assert!(rendered.contains("  baseline stale: 3\n"));
    assert!(rendered.contains("example clean"));
}

#[test]
fn render_human_verbose_metrics_use_stable_labels() {
    let report = report_with_documented_diagnostic();
    let rendered = render_human(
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
    );

    assert!(rendered.contains("verbose:\n"));
    assert!(rendered.contains("  scan time: "));
    assert!(rendered.contains("  packages selected: 1\n"));
    assert!(rendered.contains("  source files scanned: 2\n"));
    assert!(rendered.contains("  routes detected: 3\n"));
    assert!(rendered.contains("  diagnostics emitted: 1\n"));
}

#[test]
fn github_annotations_escape_map_and_dedupe() {
    let first = Diagnostic::builder(
        "WEBTEST",
        "Title, with: chars",
        Category::Project,
        Severity::Error,
    )
    .span(SourceSpan::new("src/main.rs", 7, 3))
    .message("message with 100%, comma, colon:\nand carriage\rreturn")
    .fingerprint("same-fingerprint")
    .build();
    let duplicate = Diagnostic::builder("WEBTEST", "Duplicate", Category::Project, Severity::Warn)
        .message("duplicate should not render")
        .fingerprint("same-fingerprint")
        .build();
    let notice = Diagnostic::builder("WEBINFO", "Info", Category::Project, Severity::Info)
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
    assert!(rendered
        .contains("::error file=src/main.rs,line=7,col=3,title=WEBTEST Title%2C with%3A chars::"));
    assert!(rendered.contains("100%25%2C comma%2C colon%3A%0Aand carriage%0Dreturn"));
    assert!(rendered.contains("::notice title=WEBINFO Info::heads up"));
    assert!(!rendered.contains("duplicate should not render"));
}

fn report_with_documented_diagnostic() -> DoctorReport {
    let diagnostic = Diagnostic::builder(
        "WEBTEST",
        "Example diagnostic",
        Category::Project,
        Severity::Warn,
    )
    .confidence(Confidence::Medium)
    .message("Example message")
    .docs_url("https://example.test/rules/WEBTEST")
    .build();
    DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, vec![diagnostic])
}
