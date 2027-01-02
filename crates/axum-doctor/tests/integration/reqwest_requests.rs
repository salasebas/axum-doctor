use std::error::Error;
use std::fs;

use axum_doctor::{run_check, ScanOptions, Severity};
use camino::Utf8PathBuf;

use crate::support::cases::check_cases;
use crate::support::lockfile::lock_dependencies;

type TestResult = Result<(), Box<dyn Error>>;

fn findings(source: &str, rule: &str) -> Result<Vec<(usize, Severity)>, Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/lib.rs"), source)?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = 'service'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\nreqwest = '0.12'\n",
    )?;
    fs::write(
        root.join("axum-doctor.toml"),
        format!("version = 1\n[rules]\n{rule}.enabled = true\n"),
    )?;
    lock_dependencies(root.as_std_path())?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        ..ScanOptions::default()
    })?;
    Ok(report
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.id == rule)
        .filter_map(|diagnostic| Some((diagnostic.span?.line, diagnostic.severity)))
        .collect())
}

fn check(rule: &str, cases: &[(&str, &str, &[Severity])]) -> TestResult {
    check_cases(
        cases,
        |(name, _, _)| (*name).to_owned(),
        |(_, source, expected), _| {
            let actual = findings(source, rule)?
                .into_iter()
                .map(|(_, severity)| severity)
                .collect::<Vec<_>>();
            assert_eq!(actual, *expected, "{source}");
            Ok(())
        },
    )
}

#[test]
fn clients_with_per_call_settings_cannot_be_shared() -> TestResult {
    let app = |body: &str| {
        format!(
            r#"fn app() -> Router {{ Router::new().route("/", get(fetch)) }}
            async fn fetch() {{ Hook::load(URL); }}
            struct Hook;
            impl Hook {{ fn load(url: &str) {{ {body} }} }}"#
        )
    };
    let fixed = app("reqwest::Client::builder().user_agent(\"hook\").build().unwrap_or_else(|_| reqwest::Client::new());");
    let pinned = app("reqwest::Client::builder().resolve(HOST, address(url)).build();");
    check(
        "AXD6001",
        &[
            ("fixed settings", &fixed, &[Severity::Error]),
            ("address of this call", &pinned, &[]),
        ],
    )
}

#[test]
fn methods_are_followed_only_on_a_known_receiver() -> TestResult {
    let app = |signature: &str, body: &str| {
        format!(
            r#"fn app() -> Router {{ Router::new().route("/", get(fetch)) }}
            async fn fetch({signature}) {{ {body} }}
            struct Hook;
            impl Hook {{ fn new() -> Self {{ Hook }} fn load(&self) {{ reqwest::Client::new(); }} }}"#
        )
    };
    let cases = [
        (
            "typed argument",
            app("hook: Hook", "hook.load();"),
            &[Severity::Error][..],
        ),
        (
            "extractor",
            app("State(hook): State<Hook>", "hook.load();"),
            &[Severity::Error],
        ),
        (
            "typed local",
            app("", "let hook: Hook = build(); hook.load();"),
            &[Severity::Error],
        ),
        (
            "constructed local",
            app("", "let hook = Hook::new(); hook.load();"),
            &[Severity::Error],
        ),
        (
            "another type",
            app("config: sdk::Config", "config.load();"),
            &[],
        ),
        ("unknown value", app("", "sdk::config().load();"), &[]),
        (
            "shadowed argument",
            app("hook: Hook", "let hook = sdk::config(); hook.load();"),
            &[],
        ),
        (
            "shadowed in a block",
            app("hook: Hook", "{ let hook = sdk::config(); } hook.load();"),
            &[Severity::Error],
        ),
        (
            "closure argument",
            app("hook: Hook", "all.map(|hook| hook.load());"),
            &[],
        ),
    ];
    let cases = cases
        .iter()
        .map(|(name, source, expected)| (*name, source.as_str(), *expected))
        .collect::<Vec<_>>();
    check("AXD6001", &cases)
}

#[test]
fn responses_that_explain_failures_are_not_reported() -> TestResult {
    let get = "client.get(URL).send().await?";
    let cases = [
        ("read as a file", format!("save({get}.bytes().await?);"), &[Severity::Warn][..]),
        ("status read later", format!("let r = {get}; let s = r.status(); r.text().await?;"), &[]),
        ("parsed by hand", format!("let t = {get}.text().await?; serde_json::from_str(&t)?;"), &[]),
        ("untyped value", format!("let v: Value = {get}.json().await?;"), &[]),
        ("failed decode handled", format!("let v: Option<Item> = {get}.json().await.ok();"), &[]),
        ("passed on", format!("let r = {get}; forward(r);"), &[]),
        ("checked in a guard", "match client.get(URL).send().await { Ok(r) if r.status().is_success() => {} Ok(r) => log(r.text().await), Err(_) => {} }".to_owned(), &[]),
        ("ignored on purpose", "let _ = client.post(URL).send().await;".to_owned(), &[]),
        ("not reqwest", "client.get_object().bucket(NAME).send().await?;".to_owned(), &[]),
    ]
    .map(|(name, body, expected)| {
        let source = format!("struct Item {{ id: u32 }} async fn run(client: &Client) -> Result<()> {{ {body} Ok(()) }}");
        (name, source, expected)
    });
    let cases = cases
        .iter()
        .map(|(name, source, expected)| (*name, source.as_str(), *expected))
        .collect::<Vec<_>>();
    check("AXD6003", &cases)
}
