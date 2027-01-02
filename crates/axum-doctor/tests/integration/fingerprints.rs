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
        support::enable_rules(root.as_std_path(), &["AXD9001", "AXD9002"])?;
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
        fs::write(self.dir.path().join("src/lib.rs"), source)?;
        fs::write(
            self.dir.path().join("src/main.rs"),
            "fn main() { fingerprints::run(); }",
        )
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
fn prepending_a_different_secret_keeps_the_original_accepted() -> TestResult {
    assert_new_findings(
        "AXD9002",
        r#"fn configure() {
    let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_7vL92".into());
}"#,
        r#"fn configure() {
    let billing = std::env::var("BILLING_TOKEN").unwrap_or("SYNTHETIC_3Ha21".into());
    let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_rotated".into());
}"#,
        &[2],
    )
}

#[test]
fn moving_an_impl_method_and_editing_its_arguments_keeps_the_finding_accepted() -> TestResult {
    let method = r#"struct App;
impl App {
    fn configure() {
        let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_7vL92".into());
    }
}"#;
    let moved = format!(
        "use std::fmt;\n{}",
        method.replace("SYNTHETIC_7vL92", "changed")
    );
    assert_new_findings("AXD9002", method, &moved, &[])
}

#[test]
fn module_items_survive_line_shifts() -> TestResult {
    for kind in ["const", "static"] {
        let item = format!(
            r#"{kind} KEY: Shared = Shared::new(|| std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()));"#
        );
        assert_new_findings("AXD9002", &item, &format!("use std::fmt;\n{item}"), &[])?;
    }
    Ok(())
}

#[test]
fn same_named_methods_are_distinct_across_types_and_traits() -> TestResult {
    let original = r#"impl App { fn configure() { let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); } }"#;
    let changed = format!(
        r#"impl Other {{ fn configure() {{ let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); }} }}
impl Setup for App {{ fn configure() {{ let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); }} }}
{original}"#
    );
    assert_new_findings("AXD9002", original, &changed, &[1, 2])
}

#[test]
fn repeated_secrets_on_one_line_remain_separate_findings() -> TestResult {
    assert_new_findings(
        "AXD9002",
        r#"fn configure() { let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_first".into()); }"#,
        r#"fn configure() { let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_first".into()); let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_second".into()); }"#,
        &[1],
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
fn macros_in_compact_methods_survive_line_shifts() -> TestResult {
    let method = "impl App { fn debug() { dbg!(1); } }";
    assert_new_findings("AXD4004", method, &format!("use std::fmt;\n{method}"), &[])
}

#[test]
fn functions_sharing_a_line_keep_their_own_findings() -> TestResult {
    let original =
        r#"fn app() { let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); }"#;
    let other = original.replace("app", "other");
    assert_new_findings("AXD9002", original, &format!("{other} {original}"), &[1])
}

#[test]
fn method_owners_keep_type_structure() -> TestResult {
    let original = r#"impl Setup for App { fn run() { let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); } }"#;
    let changed = format!(
        "{}\n{}\n{original}",
        original.replace("for App", "for &App"),
        original.replace("for App", "for &mut App")
    );
    assert_new_findings("AXD9002", original, &changed, &[1, 2])
}

#[test]
fn default_methods_and_associated_constants_survive_line_shifts() -> TestResult {
    for code in [
        r#"trait Setup { fn run() { let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); } }"#,
        r#"impl App { const CONNECT: Connect = || std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); }"#,
    ] {
        assert_new_findings("AXD9002", code, &format!("use std::fmt;\n{code}"), &[])?;
    }
    Ok(())
}

#[test]
fn nested_functions_keep_their_own_findings() -> TestResult {
    let original =
        r#"fn first() { let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_key".into()); }"#;
    let other = original.replace("first", "second");
    assert_new_findings(
        "AXD9002",
        &format!("fn main() {{\n{original}\n}}"),
        &format!("fn main() {{\n{other}\n{original}\n}}"),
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
        "AXD2003",
        r#"fn app() { Router::new().route("/u", post(a)).route("/u", post(b)) }"#,
        r#"fn app() { Router::new().route("/u", post(a).delete(a)).route("/u", post(b).delete(b)) }"#,
        &[1],
    )
}

#[test]
fn nested_routes_keep_their_effective_paths() -> TestResult {
    let users = r#"fn users() -> Router { Router::new().route("/:id", post(add)) }"#;
    assert_new_findings(
        "AXD2009",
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
        "AXD2009",
        r#"fn app() { Router::new().route("/users/:id", post(edit)) }"#,
        r#"fn app() { Router::new()
            .route("/users/:id/", post(edit))
            .route("/users//:id", post(edit))
            .route("/users/:name", post(edit)) }"#,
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
        "AXD2009",
        r#"fn app() { Router::new().route("/:a", post(a)) }"#,
        r#"fn app() { Router::new().route("/:a", post(a)).route("/b/:b", post(b)) }"#,
        &[1],
    )
}

#[test]
fn method_owner_excludes_literals_in_const_expressions() -> TestResult {
    let original = r#"impl App<{ "SYNTHETIC_key".len() }> { fn run() { dbg!(1); } }"#;
    assert_new_findings(
        "AXD4004",
        original,
        &original.replace("SYNTHETIC_key", "SYNTHETIC_new"),
        &[],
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
    const OLD: &str = r#"let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_old".into());"#;
    const NEW: &str = r#"let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_new".into());"#;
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

        assert_eq!(lines(&report, "AXD9002"), expected, "{name}");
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
    let mut project = Project::new(
        "fn run() {\nlet api = std::env::var(\"API_KEY\").unwrap_or(\"SYNTHETIC_old\".into());\n}",
    )?;
    project.write_baseline()?;
    project.options.baseline = Some("baseline.json".into());
    project.write_base_report(&project.options)?;
    project.write_source(
        "fn run() {\nlet api = std::env::var(\"API_KEY\").unwrap_or(\"SYNTHETIC_new\".into());\nlet api = std::env::var(\"API_KEY\").unwrap_or(\"SYNTHETIC_old\".into());\n}",
    )?;

    assert_eq!(lines(&introduced_in(&project, &[2])?, "AXD9002"), [2]);
    Ok(())
}

#[test]
fn changed_ranges_attribute_unused_suppressions_to_the_edited_lines() -> TestResult {
    let directive = "// web-doctor: ignore AXD9002 reason=\"obsolete\"\nlet retries = 3;";
    let project = Project::new(&format!("fn run() {{\n{directive}\n}}"))?;
    project.write_base_report(&project.options)?;
    project.write_source(&format!("fn run() {{\n{directive}\n{directive}\n}}"))?;

    assert_eq!(lines(&introduced_in(&project, &[2, 3])?, "AXD0007"), [2]);
    Ok(())
}

#[test]
fn suppressed_findings_do_not_shift_visible_ones() -> TestResult {
    const IGNORE: &str = r#"// web-doctor: ignore AXD9002 reason="accepted""#;
    const HIDDEN: &str =
        r#"let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_hidden".into());"#;
    const EDITED: &str =
        r#"let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_edited".into());"#;
    const OLD: &str = r#"let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_old".into());"#;
    const NEW: &str = r#"let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_new".into());"#;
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
            lines(&introduced_in(&project, changed)?, "AXD9002"),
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
// web-doctor: ignore AXD9002 reason="accepted"
let api = std::env::var("API_KEY").unwrap_or("SYNTHETIC_hidden".into());
}"#;
    let mut project = Project::new(hidden)?;
    project.options.show_suppressions = Some(true);
    project.write_base_report(&project.options)?;
    project.write_source(&hidden.replace(
        '}',
        "let api = std::env::var(\"API_KEY\").unwrap_or(\"SYNTHETIC_visible\".into());\n}",
    ))?;

    for changed in [&[][..], &[4]] {
        assert_eq!(lines(&introduced_in(&project, changed)?, "AXD9002"), [4]);
    }

    project.write_baseline()?;
    project.options.baseline = Some("baseline.json".into());
    assert_eq!(lines(&run_check(&project.options)?, "AXD9002"), [3]);
    Ok(())
}

#[test]
fn cors_clones_keep_independent_policies() -> TestResult {
    let project = Project::new(
        r#"fn run() {
    let base = CorsLayer::new();
    let private = base.clone().allow_origin(origin).allow_credentials(true);
    let public = base.allow_origin(Any);
    let broad = CorsLayer::permissive();
    let strict = broad.clone().allow_origin(o).allow_methods(m).allow_headers(h);
}
"#,
    )?;
    let report = run_check(&project.options)?;
    assert!(lines(&report, "AXD3006").is_empty());
    Ok(())
}
