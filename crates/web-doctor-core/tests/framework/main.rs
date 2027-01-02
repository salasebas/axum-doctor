mod pipeline;
mod rendering;

use std::cell::Cell;
use std::collections::BTreeMap;

use serde_json::Value;
use web_doctor_core::{
    render_github_annotations, render_human, render_json, render_rule_catalog_json,
    render_rule_catalog_sarif, render_sarif, Category, Confidence, Diagnostic, DiagnosticPolicy,
    DoctorReport, FailOn, OutputConfig, Profile, RenderOptions, RuleConfig, RuleContext,
    RuleDefinition, RuleDocs, RuleMetadata, RuleMetadataSpec, RuleRegistry, RuleSeverity, RunsWhen,
    Severity, SourceSpan, SuppressionConfig, Tool,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExampleDoctor;

impl Tool for ExampleDoctor {
    const NAME: &'static str = "cargo-example-doctor";
    const VERSION: &'static str = "7.1.2";
    const DISPLAY_NAME: &'static str = "Example Doctor";
    const INFORMATION_URI: &'static str = "https://example.org/web";
    const FINGERPRINT_KEY: &'static str = "exampleFingerprint";
    const PRUNE_COMMAND: &'static str = "example clean";
}

fn registry() -> RuleRegistry<usize, usize, &'static str> {
    let metadata = RuleMetadata::built_in(
        RuleMetadataSpec {
            id: "WEB001",
            title: "Too many routes",
            category: Category::Router,
            severity: Severity::Warn,
            confidence: Confidence::High,
            tags: &["routes"],
            explanation: "The route count exceeds the configured limit.",
            remediation: "Split the application into smaller services.",
        },
        "endpoints",
        ExampleDoctor::INFORMATION_URI,
    );
    let mut registry = RuleRegistry::<usize, usize, _>::new();
    registry.extend([RuleDefinition::new(metadata, |ctx, rule| {
        if ctx.project > ctx.config {
            vec![rule
                .diagnostic_builder()
                .message("Route limit exceeded")
                .span(SourceSpan::new("routes.rs", 4, 2))
                .build()]
        } else {
            Vec::new()
        }
    })
    .opt_in()]);
    registry
}

fn enabled(enabled: bool) -> RuleConfig {
    RuleConfig {
        enabled: Some(enabled),
        ..RuleConfig::default()
    }
}

#[test]
fn a_check_runs_only_when_its_rule_is_on() {
    use Profile::{Ci, Dev, Prod};
    use RunsWhen::{Always, BeforeRelease, OptIn};
    let mut metadata = registry().rules()[0].clone();
    for (runs_when, profile, override_, runs) in [
        (Always, Dev, None, true),
        (Always, Prod, Some(false), false),
        (BeforeRelease, Dev, None, false),
        (BeforeRelease, Dev, Some(true), true),
        (BeforeRelease, Ci, None, true),
        (BeforeRelease, Prod, Some(false), false),
        (OptIn, Prod, None, false),
        (OptIn, Dev, Some(true), true),
    ] {
        metadata.runs_when = runs_when;
        let mut registry = RuleRegistry::new();
        registry.extend([RuleDefinition::<Cell<bool>, (), _>::new(
            metadata.clone(),
            |ctx, _| {
                ctx.project.set(true);
                Vec::new()
            },
        )]);
        let overrides = override_
            .map(|value| ("WEB001".to_string(), enabled(value)))
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let settings = registry.settings(&overrides).with_profile(profile);
        let ran = Cell::new(false);
        let context = RuleContext {
            project: &ran,
            config: &(),
        };
        assert!(registry.run(&context, &settings).is_empty());
        assert_eq!(
            ran.get(),
            runs,
            "{runs_when:?}, {profile:?}, override {override_:?}"
        );
    }
}

#[test]
fn a_framework_can_run_its_own_rule_and_render_its_own_identity(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = registry();
    let overrides = BTreeMap::from([(
        "WEB001".to_string(),
        RuleConfig {
            severity: Some(RuleSeverity::Error),
            ..RuleConfig::default()
        },
    )]);
    let settings = registry.settings(&overrides);
    let raw = registry.run(
        &RuleContext {
            project: &3,
            config: &2,
        },
        &settings,
    );
    let policy = DiagnosticPolicy {
        rules: &settings,
        include_low_confidence: false,
        suppression: &SuppressionConfig::default(),
        baseline: None,
        changed_ranges: &[],
        workspace_root: "/app".into(),
    };
    let processed = policy.process(raw, &mut [], |d| format!("{}:routes", d.id), |_| None);
    let report = DoctorReport::<ExampleDoctor>::from_processed(
        "/app",
        Profile::Ci,
        FailOn::Error,
        processed,
    );
    assert!(report.has_failures(FailOn::Error));
    let json: Value = serde_json::from_str(&render_json(&report)?)?;
    assert_eq!(json["tool"]["name"], "cargo-example-doctor");
    assert_eq!(json["tool"]["version"], "7.1.2");
    assert_eq!(json["summary"]["error"], 1);
    assert_eq!(json["diagnostics"][0]["range"]["start"]["line"], 4);
    assert_eq!(
        json["diagnostics"][0]["docs_url"],
        "https://example.org/web/docs/rules/WEB001.md"
    );
    let human = render_human(&report, &OutputConfig::default(), RenderOptions::default());
    assert!(human.starts_with("Example Doctor 7.1.2\n"));
    assert!(render_github_annotations(&report)
        .contains("::error file=routes.rs,line=4,col=2,title=WEB001"));
    let rules: Value = serde_json::from_str(&render_rule_catalog_json(registry.rules())?)?;
    assert_eq!(rules[0]["execution_mode"], "endpoints");
    assert_eq!(rules[0]["enabled_by_default"], false);
    assert_eq!(rules[0]["runs_when"], "opt-in");
    let catalog: Value = serde_json::from_str(&render_rule_catalog_sarif::<ExampleDoctor, _>(
        registry.rules(),
    )?)?;
    let sarif: Value = serde_json::from_str(&render_sarif(&report, registry.rules())?)?;
    let run = &sarif["runs"][0];
    assert_eq!(
        run["tool"]["driver"]["rules"][0]["defaultConfiguration"]["enabled"],
        false
    );
    assert_eq!(
        run["tool"]["driver"]["rules"][0]["helpUri"],
        "https://example.org/web/docs/rules/WEB001.md"
    );
    assert_eq!(run["tool"], catalog["runs"][0]["tool"]);
    assert_eq!(
        run["tool"]["driver"]["informationUri"],
        "https://example.org/web"
    );
    assert_eq!(
        run["results"][0]["partialFingerprints"]["exampleFingerprint"],
        "WEB001:routes"
    );
    Ok(())
}

#[test]
fn sarif_lists_known_rules_before_unregistered_diagnostics(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = registry();
    let other = Diagnostic::builder(
        "OTHER",
        "External finding",
        Category::Config,
        Severity::Info,
    )
    .help("Check the config")
    .build();
    let mut findings = vec![other.clone(), other];
    let overrides = BTreeMap::from([("WEB001".to_string(), enabled(true))]);
    findings.extend(registry.run(
        &RuleContext {
            project: &3,
            config: &2,
        },
        &registry.settings(&overrides),
    ));
    let report = DoctorReport::<ExampleDoctor>::new("/app", Profile::Dev, FailOn::Off, findings);
    let sarif: Value = serde_json::from_str(&render_sarif(&report, registry.rules())?)?;
    let rules = sarif["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .ok_or("missing rules")?;
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0]["id"], "WEB001");
    assert_eq!(rules[1]["id"], "OTHER");
    assert_eq!(rules[1]["help"]["text"], "Check the config");
    Ok(())
}

#[test]
fn sarif_omits_the_uri_for_rules_without_documentation() -> Result<(), Box<dyn std::error::Error>> {
    let mut rule = registry().find("WEB001").ok_or("missing rule")?.clone();
    rule.docs = RuleDocs::Missing {
        reason: "No online manual",
    };
    let report = DoctorReport::<ExampleDoctor>::new(
        "/app",
        Profile::Dev,
        FailOn::Off,
        vec![rule.diagnostic_builder().build()],
    );
    for text in [
        render_rule_catalog_sarif::<ExampleDoctor, _>([&rule])?,
        render_sarif(&report, [&rule])?,
    ] {
        let sarif: Value = serde_json::from_str(&text)?;
        let descriptor = &sarif["runs"][0]["tool"]["driver"]["rules"][0];
        assert_eq!(descriptor["id"], "WEB001");
        assert!(descriptor.get("helpUri").is_none());
    }
    Ok(())
}
