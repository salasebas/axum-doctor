use std::fs;
use std::process::Command;

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::{run_check, JsonReport, Profile, ScanOptions};
use camino::Utf8PathBuf;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn assert_new_findings(rule: &str, before: &str, after: &str, lines: &[usize]) -> TestResult {
    let dir = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(dir.path().canonicalize()?)?;
    let manifest = root.join("Cargo.toml");
    let source = root.join("src/lib.rs");
    fs::create_dir(root.join("src"))?;
    fs::write(
        &manifest,
        "[package]\nname = 'fingerprints'\nversion = '0.1.0'\nedition = '2021'\n\
         [dependencies]\naxum = { path = 'axum' }\n\
         [workspace]\nexclude = ['axum']\n",
    )?;
    fs::create_dir_all(root.join("axum/src"))?;
    fs::write(
        root.join("axum/Cargo.toml"),
        "[package]\nname = 'axum'\nversion = '0.8.0'\nedition = '2021'\n",
    )?;
    fs::write(root.join("axum/src/lib.rs"), "")?;
    fs::write(&source, before)?;

    let options = ScanOptions {
        manifest_path: Some(manifest.clone()),
        profile: Some(Profile::Prod),
        offline: true,
        ..ScanOptions::default()
    };
    let base = run_check(&options)?;
    assert_eq!(base.diagnostics.iter().filter(|d| d.id == rule).count(), 1);
    fs::write(
        root.join("base.json"),
        serde_json::to_vec(&JsonReport::from(&base))?,
    )?;
    let output = Command::cargo_bin("cargo-axum-doctor")?
        .args([
            "baseline",
            "--write",
            "--profile",
            "prod",
            "--offline",
            "--output",
            "baseline.json",
            "--manifest-path",
        ])
        .arg(manifest)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!fs::read_to_string(root.join("baseline.json"))?.contains("SYNTHETIC"));

    fs::write(&source, after)?;
    let baseline = run_check(&ScanOptions {
        baseline: Some("baseline.json".into()),
        ..options.clone()
    })?;
    let introduced = run_check(&ScanOptions {
        introduced_only: true,
        base_report: Some("base.json".into()),
        ..options
    })?;
    for report in [&baseline, &introduced] {
        let found = report
            .diagnostics
            .iter()
            .filter(|d| d.id == rule)
            .map(|d| d.span.as_ref().map_or(0, |span| span.line))
            .collect::<Vec<_>>();
        assert_eq!(found, lines, "{:?}", report.mode());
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

#[test]
fn hardcoded_binds_keep_their_scope_beside_another_item() -> TestResult {
    let function = r#"fn serve() { TcpListener::bind("0.0.0.0:3000"); }"#;
    assert_new_findings(
        "AXD1004",
        function,
        &format!("const N: usize = 0; {function}"),
        &[],
    )
}
