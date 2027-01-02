use std::collections::BTreeMap;

use super::ExampleDoctor;
use web_doctor_core::{
    apply_introduced_only, Baseline, BaselineItem, Category, Confidence, Diagnostic,
    DiagnosticPolicy, DoctorReport, FailOn, IntroducedOnlyComparison, ProcessedDiagnostics,
    Profile, RuleConfig, RuleMetadata, RuleMetadataSpec, RuleSettings, RuleSeverity, RunsWhen,
    Severity, SourceRange, SourceSpan, Suppression, SuppressionConfig, Tool,
};

fn finding(id: &str, line: usize) -> Diagnostic {
    Diagnostic::builder(id, "Finding", Category::Project, Severity::Warn)
        .span(SourceSpan::new("routes.rs", line, 1))
        .build()
}

static NO_OVERRIDES: BTreeMap<String, RuleConfig> = BTreeMap::new();

fn default_settings() -> RuleSettings<'static> {
    RuleSettings::new::<()>(&[], &NO_OVERRIDES)
}

fn off_by_default(id: &'static str) -> RuleMetadata<()> {
    let mut metadata = RuleMetadata::built_in(
        RuleMetadataSpec {
            id,
            title: "Finding",
            category: Category::Project,
            severity: Severity::Warn,
            confidence: Confidence::High,
            tags: &["project"],
            explanation: "Reports a finding.",
            remediation: "Fix it.",
        },
        (),
        ExampleDoctor::INFORMATION_URI,
    );
    metadata.runs_when = RunsWhen::OptIn;
    metadata
}

fn baseline(ids: &[&str]) -> Baseline {
    Baseline {
        version: 1,
        created_at: "2026-01-01".into(),
        tool_version: ExampleDoctor::VERSION.into(),
        items: ids
            .iter()
            .map(|id| BaselineItem {
                fingerprint: format!("routes:{id}"),
                rule_id: (*id).into(),
                reason: None,
            })
            .collect(),
    }
}

#[test]
fn rules_that_are_off_leave_their_suppressions_and_baseline_entries_alone() {
    let catalog = [off_by_default("OPT_IN"), off_by_default("CONFIGURED")];
    let overrides = BTreeMap::from([
        (
            "CONFIGURED".into(),
            RuleConfig {
                enabled: Some(true),
                ..Default::default()
            },
        ),
        (
            "DISABLED".into(),
            RuleConfig {
                enabled: Some(false),
                ..Default::default()
            },
        ),
    ]);
    let settings = RuleSettings::new(&catalog, &overrides);
    let ids = ["OPT_IN", "DISABLED", "CONFIGURED", "UNREGISTERED"];
    let mut directives = ids.map(|id| Suppression {
        rule_id: id.into(),
        file: "routes.rs".into(),
        start_line: 1,
        end_line: 1,
        reason: Some("Reviewed".into()),
        used: false,
    });
    let mut baseline = baseline(&ids);
    let policy = DiagnosticPolicy {
        rules: &settings,
        include_low_confidence: false,
        suppression: &SuppressionConfig::default(),
        baseline: Some(&baseline),
        changed_ranges: &[],
        workspace_root: "/app".into(),
    };
    let result = policy.process(
        vec![finding("OPT_IN", 5)],
        &mut directives,
        |d| d.message.clone(),
        |s| {
            let unused = finding("UNUSED", s.start_line);
            Some(Diagnostic {
                message: s.rule_id.clone(),
                ..unused
            })
        },
    );
    let reported = result.diagnostics.iter().map(|d| d.message.as_str());
    assert!(reported.eq(["CONFIGURED", "UNREGISTERED"]));
    assert_eq!(result.summary.baseline_stale, 2);

    assert_eq!(baseline.prune(&result.diagnostics, &settings), 2);
    let kept = baseline.items.iter().map(|item| item.rule_id.as_str());
    assert!(kept.eq(["OPT_IN", "DISABLED"]));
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
        rules: &RuleSettings::new::<()>(&[], &rules),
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
        rules: &default_settings(),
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

fn process_suppressions(
    findings: Vec<Diagnostic>,
    directives: &mut [Suppression],
    config: &SuppressionConfig,
) -> ProcessedDiagnostics {
    DiagnosticPolicy {
        rules: &default_settings(),
        include_low_confidence: false,
        suppression: config,
        baseline: None,
        changed_ranges: &[],
        workspace_root: "/app".into(),
    }
    .process(findings, directives, |d| d.fingerprint.clone(), |_| None)
}

#[test]
fn first_eligible_suppression_wins_for_every_matching_line() {
    let directive = |start_line, end_line| Suppression {
        rule_id: "WEB001".into(),
        file: "routes.rs".into(),
        start_line,
        end_line,
        reason: Some("Reviewed".into()),
        used: true,
    };
    let mut directives = [
        Suppression {
            reason: None,
            ..directive(4, 6)
        },
        directive(4, 6),
        directive(4, 6),
        directive(2, 7),
    ];
    for require_reason in [true, false] {
        let result = process_suppressions(
            vec![finding("WEB001", 6), finding("WEB001", 4)],
            &mut directives,
            &SuppressionConfig {
                require_reason,
                ..Default::default()
            },
        );
        assert_eq!(result.summary.suppressed, 2);
        assert_eq!(
            directives.each_ref().map(|s| s.used),
            [!require_reason, require_reason, false, false]
        );
    }
}

#[test]
fn suppression_requires_the_same_rule_and_path_and_a_span() {
    let mut directives = ["src/./routes.rs", ""].map(|file| Suppression {
        rule_id: "WEB001".into(),
        file: file.into(),
        start_line: 0,
        end_line: usize::MAX,
        reason: Some("Reviewed".into()),
        used: false,
    });
    let in_src = |id| {
        Diagnostic::builder(id, "Finding", Category::Project, Severity::Warn)
            .span(SourceSpan::new("src/routes.rs", 1, 1))
            .build()
    };
    let unlocated =
        Diagnostic::builder("WEB001", "Finding", Category::Project, Severity::Warn).build();
    let result = process_suppressions(
        vec![
            in_src("WEB001"),
            in_src("WEB002"),
            finding("WEB001", 1),
            unlocated.clone(),
        ],
        &mut directives,
        &SuppressionConfig::default(),
    );
    assert_eq!(result.summary.suppressed, 1);
    assert_eq!(
        result.diagnostics,
        [unlocated, finding("WEB001", 1), in_src("WEB002")]
    );
}

#[test]
fn policy_numbers_unchanged_findings_before_edited_ones() {
    let changed_ranges = [SourceRange::new("/app/routes.rs", 2, 1, 2, 9, None)];
    let policy = DiagnosticPolicy {
        rules: &default_settings(),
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
    let baseline = baseline(&["KNOWN", "STALE"]);
    let policy = DiagnosticPolicy {
        rules: &default_settings(),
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
