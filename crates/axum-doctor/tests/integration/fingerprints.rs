use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::{run_check, JsonReport, Profile, ScanOptions, ScanReport, SourceRange};
use camino::Utf8PathBuf;

use crate::support;
use crate::support::lockfile::lock_dependencies;

type TestResult = Result<(), Box<dyn Error>>;

struct Project {
    dir: tempfile::TempDir,
    options: ScanOptions,
}

impl Project {
    fn new(source: &str) -> Result<Self, Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let root = Utf8PathBuf::try_from(dir.path().canonicalize()?)?;
        fs::create_dir(root.join("src"))?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = 'fingerprints'\nversion = '0.1.0'\nedition = '2021'\n\
             [dependencies]\naxum = '0.8'\n\
             [workspace]\n",
        )?;
        support::enable_rules(
            root.as_std_path(),
            &[
                "AXD1003", "AXD3005", "AXD4003", "AXD6002", "AXD7003", "AXD9001",
            ],
        )?;
        let project = Self {
            dir,
            options: ScanOptions {
                manifest_path: Some(root.join("Cargo.toml")),
                profile: Some(Profile::Prod),
                offline: true,
                ..ScanOptions::default()
            },
        };
        project.write_source(source)?;
        lock_dependencies(root.as_std_path())?;
        Ok(project)
    }

    fn write_source(&self, source: &str) -> std::io::Result<()> {
        fs::write(self.dir.path().join("src/lib.rs"), source)
    }

    fn write_base_report(&self, options: &ScanOptions) -> Result<ScanReport, Box<dyn Error>> {
        let base = run_check(options)?;
        fs::write(
            self.dir.path().join("base.json"),
            serde_json::to_vec(&JsonReport::from(&base))?,
        )?;
        Ok(base)
    }

    fn write_baseline_from(&self, report: &ScanReport) -> TestResult {
        let items = report
            .diagnostics
            .iter()
            .map(|d| serde_json::json!({ "rule_id": d.id, "fingerprint": d.fingerprint }))
            .collect::<Vec<_>>();
        let baseline = serde_json::json!({
            "version": 1,
            "created_at": "unix:0",
            "tool_version": "0.0.0",
            "items": items,
        });
        Ok(fs::write(self.baseline_path(), baseline.to_string())?)
    }

    fn write_baseline(&self) -> TestResult {
        let output = Command::cargo_bin("cargo-axum-doctor")?
            .args(["baseline", "--write", "--profile", "prod", "--offline"])
            .args(["--output", "baseline.json", "--manifest-path"])
            .arg(self.dir.path().join("Cargo.toml"))
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.assert_baseline_hides_secrets()
    }

    fn assert_baseline_hides_secrets(&self) -> TestResult {
        assert!(!fs::read_to_string(self.baseline_path())?.contains("SYNTHETIC"));
        Ok(())
    }

    fn baseline_path(&self) -> PathBuf {
        self.dir.path().join("baseline.json")
    }
}

#[test]
fn retired_ids_leave_active_suppressions_and_baselines_intact() -> TestResult {
    let project = Project::new(
        r#"// axum-doctor: ignore AXD1001
// axum-doctor: ignore AXD1004
// web-doctor: ignore AXD4001
// web-doctor: ignore AXD12001
// web-doctor: begin-ignore AXD0002 reason="old policy"
fn run() {
    dbg!(1);
    // web-doctor: ignore AXD4004 reason="intentional"
    dbg!(2);
}
// web-doctor: end-ignore AXD0002
"#,
    )?;
    let root = project.dir.path();
    fs::write(
        root.join("axum-doctor.toml"),
        r#"[rules]
AXD1004 = "warn"
AXD4001 = "off"
AXD11002 = "off"
AXD12001 = "error"
[rules.AXD0005]
enabled = true
severity = "error"
"#,
    )?;
    fs::write(
        root.join("baseline.json"),
        r#"{"version":1,"created_at":"unix:0","tool_version":"0.0.1","items":[
            {"rule_id":"AXD0005","fingerprint":"AXD0005:workspace:workspace:fact-Cargo-toml-workspace-resolver-missing:workspace-resolver-not-configured"},
            {"rule_id":"AXD1004","fingerprint":"AXD1004:fingerprints:src/lib.rs:4"},
            {"rule_id":"AXD4001","fingerprint":"AXD4001:fingerprints:missing-tracing-subscriber"},
            {"rule_id":"AXD12001","fingerprint":"AXD12001:tokio:multiple-majors"},
            {"rule_id":"AXD4004","fingerprint":"AXD4004:fingerprints:src/lib.rs:symbol-run:dbg-in-production-code"}
        ]}"#,
    )?;
    let output = Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(root)
        .args([
            "check",
            "--offline",
            "--baseline",
            "baseline.json",
            "--format",
            "json",
            "--fail-on",
            "info",
        ])
        .output()?;
    let stderr = std::str::from_utf8(&output.stderr)?;
    assert!(output.status.success(), "{stderr}");
    for id in ["AXD0005", "AXD1004", "AXD4001", "AXD11002", "AXD12001"] {
        let warning = format!("warning: ignoring retired rule `{id}`");
        assert_eq!(stderr.matches(&warning).count(), 1, "{stderr}");
    }
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["diagnostics"], serde_json::json!([]));
    assert_eq!(report["summary"]["suppressed"], 1);
    assert_eq!(report["summary"]["baseline_ignored"], 1);
    assert_eq!(report["summary"]["baseline_stale"], 4);
    Ok(())
}

fn lines(report: &ScanReport, rule: &str) -> Vec<usize> {
    report
        .diagnostics
        .iter()
        .filter(|d| d.id == rule)
        .map(|d| d.span.as_ref().map_or(0, |span| span.line))
        .collect()
}

fn assert_new_findings(rule: &str, before: &str, after: &str, expected: &[usize]) -> TestResult {
    let project = Project::new(before)?;
    let options = &project.options;
    let base = project.write_base_report(options)?;
    assert_eq!(lines(&base, rule).len(), 1);
    project.write_baseline_from(&base)?;
    project.assert_baseline_hides_secrets()?;

    project.write_source(after)?;
    let baseline = run_check(&ScanOptions {
        baseline: Some("baseline.json".into()),
        ..options.clone()
    })?;
    let introduced = run_check(&ScanOptions {
        introduced_only: true,
        base_report: Some("base.json".into()),
        ..options.clone()
    })?;
    for report in [&baseline, &introduced] {
        assert_eq!(lines(report, rule), expected, "{:?}", report.mode());
    }
    assert_eq!(baseline.summary.baseline_stale, 0);
    assert_eq!(baseline.summary.baseline_ignored, base.diagnostics.len());
    Ok(())
}

#[test]
fn prepending_a_different_secret_keeps_the_original_binding_accepted() -> TestResult {
    assert_new_findings(
        "AXD7003",
        r#"fn configure() {
    let api_key = "SYNTHETIC_7vL92";
}"#,
        r#"fn configure() {
    let password = "SYNTHETIC_3Ha21";
    let api_key = "SYNTHETIC_rotated";
}"#,
        &[2],
    )
}

#[test]
fn moving_an_impl_method_and_rotating_the_literal_keeps_the_finding_accepted() -> TestResult {
    let method = r#"struct App;
impl App {
    fn configure() {
        let api_key = "SYNTHETIC_7vL92";
    }
}"#;
    let moved = format!(
        "use std::fmt;\n{}",
        method.replace("SYNTHETIC_7vL92", "changed")
    );
    assert_new_findings("AXD7003", method, &moved, &[])
}

#[test]
fn module_secrets_survive_line_shifts() -> TestResult {
    for kind in ["const", "static"] {
        let item = format!(r#"{kind} API_KEY: &str = "SYNTHETIC_key";"#);
        assert_new_findings("AXD7003", &item, &format!("use std::fmt;\n{item}"), &[])?;
    }
    Ok(())
}

#[test]
fn same_named_methods_are_distinct_across_types_and_traits() -> TestResult {
    let original = r#"impl App { fn configure() { let api_key = "SYNTHETIC_key"; } }"#;
    let changed = format!(
        r#"impl Other {{ fn configure() {{ let api_key = "SYNTHETIC_key"; }} }}
impl Setup for App {{ fn configure() {{ let api_key = "SYNTHETIC_key"; }} }}
{original}"#
    );
    assert_new_findings("AXD7003", original, &changed, &[1, 2])
}

#[test]
fn repeated_bindings_on_one_line_remain_separate_findings() -> TestResult {
    assert_new_findings(
        "AXD7003",
        r#"fn configure() { let token = "SYNTHETIC_first"; }"#,
        r#"fn configure() { let token = "SYNTHETIC_first"; let token = "SYNTHETIC_second"; }"#,
        &[1],
    )
}

#[test]
fn client_bindings_survive_preceding_insertions() -> TestResult {
    assert_new_findings(
        "AXD6002",
        "fn clients() {
    let existing = reqwest::Client::builder().build();
}",
        "fn clients() {
    let new = reqwest::Client::builder().build();
    let existing = reqwest::Client::builder().build();
}",
        &[2],
    )
}

#[test]
fn anonymous_clients_count_separately() -> TestResult {
    let client = "let _ = reqwest::Client::builder().build();";
    assert_new_findings(
        "AXD6002",
        &format!("fn clients() {{\n{client}\n}}"),
        &format!("fn clients() {{\nreqwest::ClientBuilder::new().build();\n{client}\n{client}\n}}"),
        &[2, 4],
    )
}

#[test]
fn adding_a_debug_call_on_an_accepted_line_reports_the_extra_call() -> TestResult {
    let original = "fn run() { dbg!(1); }";
    for changed in [
        "fn run() { dbg!(1); dbg!(2); }",
        "fn run() { dbg!(dbg!(1)); }",
        "fn run() { dbg!(f(dbg!(1))); }",
    ] {
        assert_new_findings("AXD4004", original, changed, &[1])?;
    }
    Ok(())
}

#[test]
fn a_local_serve_alias_only_marks_prints_inside_its_scope() -> TestResult {
    let project = Project::new(
        r#"struct Server;
impl Server {
    fn start() {
        use axum::serve as run;
        if ready { println!("up"); run(t, app); }
        mod nested { fn cli() { println!("nested"); run(); } }
    }
    fn cli() { println!("result"); run(); }
}"#,
    )?;
    assert_eq!(lines(&run_check(&project.options)?, "AXD4003"), [5]);
    Ok(())
}

#[test]
fn only_server_prints_count_on_a_line_shared_with_a_command() -> TestResult {
    for before in [
        r#"fn start() { println!("up"); axum::serve(t, app); } fn cli() { println!("result"); }"#,
        r#"fn cli() { println!("result"); } async fn handle() { println!("up"); }
fn app() -> Router { Router::new().route("/", get(handle)) }"#,
    ] {
        let after = before.replace(
            r#"println!("up");"#,
            r#"println!("up"); eprintln!("ready");"#,
        );
        assert_new_findings("AXD4003", before, &after, &[1])?;
    }
    Ok(())
}

#[test]
fn macros_in_compact_methods_survive_line_shifts() -> TestResult {
    let method = "impl App { fn debug() { dbg!(1); } }";
    assert_new_findings("AXD4004", method, &format!("use std::fmt;\n{method}"), &[])
}

#[test]
fn functions_sharing_a_line_keep_their_own_bindings() -> TestResult {
    let original = r#"fn app() { let api_key = "SYNTHETIC_key"; }"#;
    let other = original.replace("app", "other");
    assert_new_findings("AXD7003", original, &format!("{other} {original}"), &[1])
}

#[test]
fn method_owners_keep_type_structure() -> TestResult {
    let original = r#"impl Setup for App { fn run() { let token = "SYNTHETIC_key"; } }"#;
    let changed = format!(
        "{}\n{}\n{original}",
        original.replace("for App", "for &App"),
        original.replace("for App", "for &mut App")
    );
    assert_new_findings("AXD7003", original, &changed, &[1, 2])
}

#[test]
fn default_methods_and_associated_constants_survive_line_shifts() -> TestResult {
    for code in [
        r#"trait Setup { fn run() { let token = "SYNTHETIC_key"; } }"#,
        r#"impl App { const C: Config = Config { token: "SYNTHETIC_key" }; }"#,
    ] {
        assert_new_findings("AXD7003", code, &format!("use std::fmt;\n{code}"), &[])?;
    }
    Ok(())
}

#[test]
fn nested_functions_keep_their_own_bindings() -> TestResult {
    let original = r#"fn first() { let token = "SYNTHETIC_key"; }"#;
    let other = original.replace("first", "second");
    assert_new_findings(
        "AXD7003",
        &format!("fn main() {{\n{original}\n}}"),
        &format!("fn main() {{\n{other}\n{original}\n}}"),
        &[2],
    )
}

#[test]
fn clients_in_one_binding_keep_their_constructors() -> TestResult {
    let client = "reqwest::Client::builder().build(),";
    assert_new_findings(
        "AXD6002",
        &format!("fn run() {{ let clients = [\n{client}\n]; }}"),
        &format!(
            "fn run() {{ let clients = [\nreqwest::ClientBuilder::new().build(),\n{client}\n]; }}"
        ),
        &[2],
    )
}

#[test]
fn adjacent_items_do_not_take_a_macro_finding() -> TestResult {
    let original = "fn debug() { dbg!(1); }";
    assert_new_findings(
        "AXD4004",
        original,
        &format!("const N: usize = 0; {original}"),
        &[],
    )
}

#[test]
fn chained_route_methods_keep_their_own_identities() -> TestResult {
    assert_new_findings(
        "AXD9001",
        r#"fn app() { Router::new().route("/u", get(list).post(add)) }"#,
        r#"fn app() { Router::new().route("/u", get(list).post(add).delete(remove)) }"#,
        &[1],
    )
}

#[test]
fn nested_routes_keep_their_effective_paths() -> TestResult {
    let users = r#"fn users() -> Router { Router::new().route("/", post(add)) }"#;
    assert_new_findings(
        "AXD9001",
        &format!("{users}\nfn app() {{ Router::new().nest(\"/a\", users()) }}"),
        &format!(
            "{users}\nfn app() {{ Router::new().nest(\"/a\", users()).nest(\"/b\", users()) }}"
        ),
        &[1],
    )
}

#[test]
fn slash_variants_have_distinct_route_fingerprints() -> TestResult {
    assert_new_findings(
        "AXD9001",
        r#"fn app() { Router::new().route("/users/{id}", post(edit)) }"#,
        r#"fn app() { Router::new()
            .route("/users/{id}/", post(edit))
            .route("/users//{id}", post(edit))
            .route("/users/{name}", post(edit)) }"#,
        &[2, 3],
    )
}

#[test]
fn equivalent_route_paths_on_distinct_lines_stay_separate() -> TestResult {
    assert_new_findings(
        "AXD2009",
        "fn app() { Router::new()\n.route(\"/:a\", get(a)) }",
        "fn app() { Router::new()\n.route(\"/:a\", get(a))\n.route(\"/:b\", get(b)) }",
        &[3],
    )
}

#[test]
fn same_line_routes_keep_their_own_paths() -> TestResult {
    assert_new_findings(
        "AXD9001",
        r#"fn app() { Router::new().route("/a", post(a)) }"#,
        r#"fn app() { Router::new().route("/a", post(a)).route("/b", post(b)) }"#,
        &[1],
    )
}

#[test]
fn method_owner_excludes_literals_in_const_expressions() -> TestResult {
    let original =
        r#"impl App<{ "SYNTHETIC_key".len() }> { fn run() { let token = "SYNTHETIC_value"; } }"#;
    assert_new_findings(
        "AXD7003",
        original,
        &original.replace("SYNTHETIC_key", "SYNTHETIC_new"),
        &[],
    )
}

#[test]
fn unrelated_block_binding_does_not_rename_a_client() -> TestResult {
    let client = "reqwest::Client::builder().build();";
    assert_new_findings(
        "AXD6002",
        &format!("fn run() {{ {client} }}"),
        &format!("fn run() {{ let other = {{ {client} 123 }}; }}"),
        &[],
    )
}

#[test]
fn wrapped_clients_keep_their_binding_after_an_insertion() -> TestResult {
    let client = "Arc::new(reqwest::Client::builder().build())";
    assert_new_findings(
        "AXD6002",
        &format!("fn run() {{\nlet existing = {client};\n}}"),
        &format!("fn run() {{\nlet added = {client};\nlet existing = {client};\n}}"),
        &[2],
    )
}

fn introduced_in(project: &Project, changed_lines: &[usize]) -> Result<ScanReport, Box<dyn Error>> {
    Ok(run_check(&ScanOptions {
        introduced_only: true,
        base_report: Some("base.json".into()),
        changed_ranges: changed_lines
            .iter()
            .map(|line| SourceRange::new("src/lib.rs", *line, 1, *line, 80, None))
            .collect(),
        ..project.options.clone()
    })?)
}

#[test]
fn changed_ranges_attribute_identical_findings_to_the_edited_lines() -> TestResult {
    const OLD: &str = r#"let api_key = "SYNTHETIC_old";"#;
    const NEW: &str = r#"let api_key = "SYNTHETIC_new";"#;
    const OTHER: &str = "let retries = 3;";
    for (name, before, after, changed, expected) in [
        (
            "insert before",
            &[OLD][..],
            &[NEW, OLD][..],
            &[2][..],
            &[2][..],
        ),
        ("insert after", &[OLD], &[OLD, NEW], &[3], &[3]),
        ("insert between", &[OLD, OLD], &[OLD, NEW, OLD], &[3], &[3]),
        ("insert around", &[OLD], &[NEW, OLD, NEW], &[2, 4], &[2, 4]),
        ("edit in place", &[OLD, OLD], &[NEW, OLD], &[2], &[]),
        (
            "edit and insert",
            &[OLD, OLD],
            &[NEW, NEW, OLD],
            &[2, 3],
            &[3],
        ),
        ("delete", &[OLD, OLD], &[OTHER, OLD], &[2], &[]),
        ("delete and insert", &[OLD, OLD], &[OLD, NEW], &[3], &[]),
        ("unrelated edit", &[OLD, OLD], &[OTHER, OLD, OLD], &[2], &[]),
    ] {
        let source = |body: &[&str]| format!("fn run() {{\n{}\n}}", body.join("\n"));
        let project = Project::new(&source(before))?;
        project.write_base_report(&project.options)?;
        project.write_source(&source(after))?;

        let report = introduced_in(&project, changed)?;

        assert_eq!(lines(&report, "AXD7003"), expected, "{name}");
        let diff = report.diff().ok_or("missing diff")?;
        assert_eq!(diff.scoped_out_diagnostic_count, 0, "{name}");
        assert_eq!(
            diff.unchanged_diagnostic_count,
            diff.current_diagnostic_count - expected.len(),
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn changed_ranges_keep_a_baselined_finding_matched() -> TestResult {
    let mut project = Project::new("fn run() {\nlet token = \"SYNTHETIC_old\";\n}")?;
    project.write_baseline()?;
    project.options.baseline = Some("baseline.json".into());
    project.write_base_report(&project.options)?;
    project.write_source(
        "fn run() {\nlet token = \"SYNTHETIC_new\";\nlet token = \"SYNTHETIC_old\";\n}",
    )?;

    assert_eq!(lines(&introduced_in(&project, &[2])?, "AXD7003"), [2]);
    Ok(())
}

#[test]
fn changed_ranges_attribute_unused_suppressions_to_the_edited_lines() -> TestResult {
    let directive = "// web-doctor: ignore AXD7003 reason=\"obsolete\"\nlet retries = 3;";
    let project = Project::new(&format!("fn run() {{\n{directive}\n}}"))?;
    project.write_base_report(&project.options)?;
    project.write_source(&format!("fn run() {{\n{directive}\n{directive}\n}}"))?;

    assert_eq!(lines(&introduced_in(&project, &[2, 3])?, "AXD0007"), [2]);
    Ok(())
}

#[test]
fn suppressed_findings_do_not_shift_visible_ones() -> TestResult {
    const IGNORE: &str = r#"// web-doctor: ignore AXD7003 reason="accepted""#;
    const HIDDEN: &str = r#"let api_key = "SYNTHETIC_hidden";"#;
    const EDITED: &str = r#"let api_key = "SYNTHETIC_edited";"#;
    const OLD: &str = r#"let api_key = "SYNTHETIC_old";"#;
    const NEW: &str = r#"let api_key = "SYNTHETIC_new";"#;
    for (name, before, after, changed, expected) in [
        (
            "insert and edit the suppressed line",
            &[IGNORE, HIDDEN, OLD][..],
            &[NEW, IGNORE, EDITED, OLD][..],
            &[2, 4][..],
            &[2][..],
        ),
        (
            "edit the suppressed line",
            &[IGNORE, HIDDEN, OLD],
            &[IGNORE, EDITED, OLD],
            &[3],
            &[],
        ),
        (
            "edit the visible line",
            &[OLD, IGNORE, HIDDEN],
            &[EDITED, IGNORE, HIDDEN],
            &[2],
            &[],
        ),
        (
            "replace the suppressed finding",
            &[IGNORE, HIDDEN, OLD],
            &[OLD, NEW],
            &[3],
            &[3],
        ),
        (
            "delete the suppressed finding without ranges",
            &[IGNORE, HIDDEN, OLD],
            &[OLD],
            &[],
            &[],
        ),
    ] {
        let source = |body: &[&str]| format!("fn run() {{\n{}\n}}", body.join("\n"));
        let mut project = Project::new(&source(before))?;
        project.write_base_report(&project.options)?;
        project.write_baseline()?;
        project.write_source(&source(after))?;
        if !changed.is_empty() {
            project.options.changed_files = vec!["src/lib.rs".into()];
        }

        assert_eq!(
            lines(&introduced_in(&project, changed)?, "AXD7003"),
            expected,
            "{name}"
        );
        project.options.baseline = Some("baseline.json".into());
        let baselined = introduced_in(&project, changed)?;
        assert_eq!(baselined.summary.baseline_stale, 0, "{name}");
    }
    Ok(())
}

#[test]
fn showing_suppressions_keeps_visible_findings_separate() -> TestResult {
    let hidden = r#"fn run() {
// web-doctor: ignore AXD7003 reason="accepted"
let api_key = "SYNTHETIC_hidden";
}"#;
    let mut project = Project::new(hidden)?;
    project.options.show_suppressions = Some(true);
    project.write_base_report(&project.options)?;
    project.write_source(&hidden.replace('}', "let api_key = \"SYNTHETIC_visible\";\n}"))?;

    for changed in [&[][..], &[4]] {
        assert_eq!(lines(&introduced_in(&project, changed)?, "AXD7003"), [4]);
    }

    project.write_baseline()?;
    project.options.baseline = Some("baseline.json".into());
    assert_eq!(lines(&run_check(&project.options)?, "AXD7003"), [3]);
    Ok(())
}

#[test]
fn expression_findings_survive_reformatting_and_count_same_line_additions() -> TestResult {
    for (id, single, reformatted, additional) in [
        (
            "AXD1003",
            "axum::serve(listener, app).await;",
            "axum ::\nserve(\n    listener,\n    app,\n).await;",
            "axum::serve(other, admin).await;",
        ),
        (
            "AXD3005",
            "CorsLayer::new().allow_origin(Any).allow_methods(Any).allow_headers(Any);",
            "CorsLayer::new()\n    .allow_origin(Any)\n    .allow_methods(Any)\n    .allow_headers(Any);",
            "CorsLayer::permissive();",
        ),
        (
            "AXD3005",
            "CorsLayer::permissive();",
            "CorsLayer ::\npermissive(\n);",
            "CorsLayer::permissive();",
        ),
    ] {
        let source = |body: &str| format!("async fn run() {{\n    {body}\n}}");
        let mut project = Project::new(&source(single))?;
        fs::write(
            project.dir.path().join("axum-doctor.toml"),
            format!("[rules]\n{id} = 'warn'\n"),
        )?;
        let initial = run_check(&project.options)?;
        assert_eq!(lines(&initial, id), [2], "{single}");
        project.write_baseline()?;

        project.write_source(&source(reformatted))?;
        let reformatted_report = run_check(&project.options)?;
        let range = reformatted_report
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.id == id)
            .and_then(|diagnostic| diagnostic.range.as_ref())
            .ok_or("missing expression range")?;
        assert_eq!(range.start.column, 5, "{reformatted}");
        assert_eq!(range.end.line, 1 + reformatted.lines().count(), "{reformatted}");

        project.options.baseline = Some("baseline.json".into());
        let report = run_check(&project.options)?;
        assert!(lines(&report, id).is_empty(), "{reformatted}");
        assert_eq!(report.summary.baseline_ignored, 1, "{reformatted}");
        assert_eq!(report.summary.baseline_stale, 0, "{reformatted}");

        project.write_source(&source(&format!("{single} {additional}")))?;
        let report = run_check(&project.options)?;
        assert_eq!(report.summary.baseline_ignored, 1, "{single}");
        assert_eq!(report.summary.baseline_stale, 0, "{single}");
        assert_eq!(lines(&report, id), [2], "{single}");
        let span = report
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.id == id)
            .and_then(|diagnostic| diagnostic.span.as_ref())
            .ok_or("missing diagnostic location")?;
        assert_eq!(span.column, 6 + single.len(), "{single}");
    }
    Ok(())
}

#[test]
fn syntax_findings_ignore_text_and_check_each_policy_and_server() -> TestResult {
    let project = Project::new(
        r#"use axum::serve as run_server;
use tower_http::cors::CorsLayer;
async fn run() {
    // axum::serve(listener, app); CorsLayer::permissive();
    let sample = "axum::serve(listener, app); CorsLayer::permissive();";
    (axum::serve(listener, app)).with_graceful_shutdown(signal()).await;
    run_server(listener, app).await;
    axum::serve(listener, app).await;
    other::serve(listener, app).await;
    OtherLayer::new().allow_origin(Any);
    CorsLayer::permissive().allow_origin(origin).allow_methods(methods).allow_headers(headers);
    CorsLayer::default().allow_headers(tower_http::cors::Any);
    CorsLayer::new().allow_origin(Any).allow_origin(origin);
}
#[cfg(test)]
async fn test_run() {
    axum::serve(listener, app).await;
    CorsLayer::permissive();
}
"#,
    )?;
    let report = run_check(&project.options)?;
    assert_eq!(lines(&report, "AXD1003"), [7, 8]);
    assert_eq!(lines(&report, "AXD3005"), [12]);
    Ok(())
}

#[test]
fn expression_findings_follow_local_builders_and_macro_arguments() -> TestResult {
    let project = Project::new(
        r#"async fn run() {
    use axum::serve as start;
    let server = start(l, app).tcp_nodelay(true);
    server.with_graceful_shutdown(signal()).await;
    let mut server = axum::serve(l, app);
    server = axum::serve(m, app);
    server.with_graceful_shutdown(signal()).await;
    tokio::select! { _ = axum::serve::serve(l, app) => {} }
    tokio::try_join!(start(l, app), start(m, app));
    stringify!(axum::serve(l, app));
    #[cfg(test)]
    tokio::try_join!(axum::serve(l, app), axum::serve(m, app));
    let cors = CorsLayer::new();
    let cors = cors.allow_origin(Any);
    use_layer(cors);
    let restricted = CorsLayer::permissive();
    let restricted = restricted.allow_origin(origin).allow_methods(methods).allow_headers(headers);
    use_layer(restricted);
    wrap!(CorsLayer::permissive());
    stringify!(CorsLayer::permissive());
}
"#,
    )?;
    let report = run_check(&project.options)?;
    assert_eq!(lines(&report, "AXD1003"), [5, 8, 9, 9]);
    assert_eq!(lines(&report, "AXD3005"), [13, 19]);
    Ok(())
}

#[test]
fn expression_locations_exclude_attributes_and_evidence_excludes_arguments() -> TestResult {
    let project = Project::new(
        r#"async fn run() {
    #[cfg(feature = "public")]
    axum::serve(listener, app_with_token("SYNTHETIC_REVIEW_VALUE")).await;
    #[cfg(feature = "public")]
    CorsLayer::permissive();
    (CorsLayer::new()).allow_origin(Any).allow_headers(headers("SYNTHETIC_REVIEW_VALUE"));
}
"#,
    )?;
    let report = run_check(&project.options)?;
    assert_eq!(lines(&report, "AXD1003"), [3]);
    assert_eq!(lines(&report, "AXD3005"), [5, 6]);
    for diagnostic in report
        .diagnostics
        .iter()
        .filter(|diagnostic| matches!(diagnostic.id.as_str(), "AXD1003" | "AXD3005"))
    {
        assert_eq!(
            diagnostic
                .span
                .as_ref()
                .ok_or("missing source span")?
                .column,
            5
        );
        assert!(diagnostic
            .evidence
            .iter()
            .all(|fact| !fact.value.contains("SYNTHETIC_REVIEW_VALUE")));
    }
    Ok(())
}

#[test]
fn cors_clones_keep_independent_policies() -> TestResult {
    let project = Project::new(
        r#"fn run() {
    let base = CorsLayer::new();
    let private = base.clone().allow_origin(origin).allow_credentials(true);
    let public = base.allow_origin(Any);
    let base = CorsLayer::new();
    let first = base.clone().allow_methods(Any);
    let second = base.clone().allow_headers(Any);
    let broad = CorsLayer::permissive();
    let strict = broad.clone().allow_origin(o).allow_methods(m).allow_headers(h);
    use_both(broad.clone(), broad.clone());
    use_layer(strict);
}
"#,
    )?;
    let report = run_check(&project.options)?;
    assert_eq!(lines(&report, "AXD3005"), [2, 6, 7, 8]);
    assert!(lines(&report, "AXD3006").is_empty());
    Ok(())
}

#[test]
fn shutdown_tracking_respects_nested_scopes_and_local_shadowing() -> TestResult {
    let project = Project::new(
        r#"use axum::serve;
async fn run() {
    let server = serve(listener, app);
    tokio::spawn(async move { server.with_graceful_shutdown(signal()).await });
    let server = serve(listener, app);
    if flag {
        server.with_graceful_shutdown(signal()).await;
    } else {
        server.with_graceful_shutdown(other_signal()).await;
    }
    let server = serve(listener, app);
    if flag {
        server.with_graceful_shutdown(signal()).await;
    } else {
        server.await;
    }
    {
        let serve = || {};
        { serve(); }
    }
    serve(listener, app).await;
}
"#,
    )?;
    let report = run_check(&project.options)?;
    assert_eq!(lines(&report, "AXD1003"), [11, 21]);
    Ok(())
}
