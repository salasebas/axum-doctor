use std::collections::BTreeMap;

use super::ExampleDoctor;
use web_doctor_core::{
    apply_introduced_only, Baseline, BaselineItem, Category, Confidence, Diagnostic,
    DiagnosticPolicy, DoctorReport, FailOn, IntroducedOnlyComparison, Profile, RuleConfig,
    RuleSeverity, Severity, SourceRange, SourceSpan, Suppression, SuppressionConfig, Tool,
};

fn finding(id: &str, line: usize) -> Diagnostic {
    Diagnostic::builder(id, "Finding", Category::Project, Severity::Warn)
        .span(SourceSpan::new("routes.rs", line, 1))
        .build()
}

#[test]
fn policy_applies_overrides_before_filtering_and_fingerprinting() {
    let rules = BTreeMap::from([
        (
            "DISABLED".into(),
            RuleConfig {
                severity: Some(RuleSeverity::Off),
                ..Default::default()
            },
        ),
        (
            "HIDDEN".into(),
            RuleConfig {
                confidence: Some(Confidence::Low),
                ..Default::default()
            },
        ),
        (
            "VISIBLE".into(),
            RuleConfig {
                severity: Some(RuleSeverity::Error),
                ..Default::default()
            },
        ),
    ]);
    let policy = DiagnosticPolicy {
        rules: &rules,
        include_low_confidence: false,
        suppression: &SuppressionConfig::default(),
        baseline: None,
        changed_ranges: &[],
        workspace_root: "/app".into(),
    };
    let result = policy.process(
        vec![
            finding("DISABLED", 1),
            finding("HIDDEN", 2),
            finding("VISIBLE", 3),
        ],
        &mut [],
        |d| format!("{}:{:?}", d.id, d.severity),
        |_| None,
    );
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(result.diagnostics[0].fingerprint, "VISIBLE:Error");
    assert_eq!(result.diagnostics[0].confidence, Confidence::High);
}

#[test]
fn policy_deduplicates_before_suppression_and_reports_unused_directives() {
    let directive = |line| Suppression {
        rule_id: "WEB001".into(),
        file: "routes.rs".into(),
        start_line: line,
        end_line: line,
        reason: Some("Reviewed".into()),
        used: false,
    };
    let mut directives = [directive(4), directive(6)];
    let policy = DiagnosticPolicy {
        rules: &BTreeMap::new(),
        include_low_confidence: false,
        suppression: &SuppressionConfig::default(),
        baseline: None,
        changed_ranges: &[],
        workspace_root: "/app".into(),
    };
    let result = policy.process(
        vec![
            finding("WEB001", 4),
            finding("WEB001", 4),
            finding("WEB001", 5),
        ],
        &mut directives,
        |d| d.fingerprint.clone(),
        |s| Some(finding("UNUSED", s.start_line)),
    );
    assert!(directives[0].used);
    assert!(!directives[1].used);
    assert_eq!(result.summary.suppressed, 1);
    assert_eq!(
        result.diagnostics,
        [finding("WEB001", 5), finding("UNUSED", 6)]
    );
}

#[test]
fn policy_numbers_unchanged_findings_before_edited_ones() {
    let changed_ranges = [SourceRange::new("/app/routes.rs", 2, 1, 2, 9, None)];
    let policy = DiagnosticPolicy {
        rules: &BTreeMap::new(),
        include_low_confidence: false,
        suppression: &SuppressionConfig::default(),
        baseline: None,
        changed_ranges: &changed_ranges,
        workspace_root: "/app".into(),
    };
    let result = policy.process(
        vec![
            finding("WEB001", 2),
            finding("WEB001", 4),
            finding("WEB001", 3),
        ],
        &mut [],
        |d| d.id.clone(),
        |_| None,
    );
    let fingerprints = result.diagnostics.iter().map(|d| d.fingerprint.as_str());
    assert!(fingerprints.eq(["WEB001:occurrence-3", "WEB001", "WEB001:occurrence-2"]));
}

#[test]
fn baseline_filters_current_fingerprints_and_counts_stale_entries() {
    let baseline = Baseline {
        version: 1,
        created_at: "2026-01-01".into(),
        tool_version: ExampleDoctor::VERSION.into(),
        items: ["KNOWN", "STALE"]
            .map(|id| BaselineItem {
                fingerprint: format!("routes:{id}"),
                rule_id: id.into(),
                reason: None,
            })
            .into(),
    };
    let policy = DiagnosticPolicy {
        rules: &BTreeMap::new(),
        include_low_confidence: false,
        suppression: &SuppressionConfig::default(),
        baseline: Some(&baseline),
        changed_ranges: &[],
        workspace_root: "/app".into(),
    };
    let result = policy.process(
        vec![finding("KNOWN", 2), finding("NEW", 3)],
        &mut [],
        |d| format!("routes:{}", d.id),
        |_| None,
    );
    assert_eq!(result.summary.baseline_ignored, 1);
    assert_eq!(result.summary.baseline_stale, 1);
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(result.diagnostics[0].id, "NEW");
}

#[test]
fn scope_exceptions_keep_new_findings_but_never_restore_base_fingerprints(
) -> Result<(), Box<dyn std::error::Error>> {
    let report = DoctorReport::<ExampleDoctor>::new(
        "/app",
        Profile::Ci,
        FailOn::Warn,
        vec![
            finding("BASE", 2),
            finding("GLOBAL", 3),
            finding("LOCAL", 4),
        ],
    );
    let comparison = IntroducedOnlyComparison {
        base_fingerprints: [finding("BASE", 2).fingerprint].into(),
        base_diagnostic_count: 1,
        base: None,
        head: None,
        changed_files: vec!["other.rs".into()],
        changed_ranges: vec![],
    };
    let result = apply_introduced_only(report, comparison, |d| d.id != "LOCAL");
    assert_eq!(result.diagnostics, [finding("GLOBAL", 3)]);
    let diff = result.diff().ok_or("missing diff")?;
    assert_eq!(diff.unchanged_diagnostic_count, 1);
    assert_eq!(diff.scoped_out_diagnostic_count, 1);
    assert_eq!(diff.introduced_diagnostic_count, 1);
    Ok(())
}
