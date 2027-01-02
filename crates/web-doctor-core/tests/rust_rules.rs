#![cfg(feature = "rust-rules")]
#![expect(
    clippy::disallowed_methods,
    reason = "each test parses its own source text"
)]

use std::collections::BTreeSet;

use camino::Utf8Path;
use syn::spanned::Spanned;
use web_doctor_core::rust_rules::{
    dbg_macro, debug_prints, docker_debug_build, docker_latest, duplicate_runtime_crates,
    hardcoded_bind, hardcoded_secret,
    missing_lockfile::{self, Lockfile},
    missing_tracing_subscriber, reqwest_client_without_timeout, suppression_missing_reason,
    unparsed_source, unused_suppression, workspace_resolver, HandlerRule, Source, TestCode,
};
use web_doctor_core::{RuleMetadata, RuleMetadataSpec, SourceSpan, Suppression, SuppressionConfig};

fn metadata(spec: RuleMetadataSpec) -> RuleMetadata<()> {
    RuleMetadata::built_in(spec, (), "https://example.org/server")
}

fn source(text: &str) -> Source<'_> {
    Source {
        package: "server",
        path: Utf8Path::new("src/main.rs"),
        text,
    }
}

#[test]
fn source_checks_use_the_callers_ids_paths_and_in_memory_text(
) -> Result<(), Box<dyn std::error::Error>> {
    let debug = metadata(dbg_macro::spec("APP01"));
    let file = source("fn run() {\n    dbg!(value);\n}");
    let findings = dbg_macro::check(&debug, file, &syn::parse_file(file.text)?);
    assert_eq!(findings.len(), 1);
    let diagnostic = &findings[0];
    assert_eq!(diagnostic.id, "APP01");
    assert_eq!(diagnostic.span, Some(SourceSpan::new(file.path, 2, 5)));
    assert_eq!(diagnostic.fingerprint, "APP01:server:src/main.rs:2:5");
    assert_eq!(
        diagnostic.docs_url.as_deref(),
        Some("https://example.org/server/docs/rules/APP01.md")
    );

    let bind = metadata(hardcoded_bind::spec("APP02"));
    assert_eq!(
        hardcoded_bind::check(&bind, source(r#"TcpListener::bind("127.0.0.1:9000")"#)).len(),
        1
    );
    assert!(hardcoded_bind::check(&bind, source("TcpListener::bind(settings.address)")).is_empty());
    Ok(())
}

#[test]
fn masking_test_code_preserves_production_columns() -> Result<(), Box<dyn std::error::Error>> {
    let text = concat!(
        "fn café() {} #[cfg(test)] use crate::Été; fn live() {\r\n",
        "    #[cfg(test)] let _ = \"🦀\"; TcpListener::bind(\"127.0.0.1:80\");\r\n",
        "} #[test] fn check() {\r\n",
        "    dbg!(true);\r\n",
        "} fn end() {}",
    );
    let syntax = syn::parse_file(text)?;
    let tests = TestCode::find(&syntax);
    let masked = tests.mask(text);
    assert_eq!(
        masked,
        format!(
            "fn café() {{}}{blank:30}fn live() {{\r\n\
             {blank:30}TcpListener::bind(\"127.0.0.1:80\");\r\n\
             }}{blank:21}\r\n{blank:15}\r\n  fn end() {{}}",
            blank = "",
        ),
    );
    Ok(())
}

#[test]
fn masking_test_code_excludes_test_markers_inside_production_items(
) -> Result<(), Box<dyn std::error::Error>> {
    let text = "struct State { #[cfg(test)] trace: TraceLayer, pool: Pool }
                fn add(#[cfg(test)] user: AuthUser, id: Id) { save(id); }";
    let syntax = syn::parse_file(text)?;
    let tests = TestCode::find(&syntax);
    let masked = tests.mask(text);
    let function = syntax.items.last().ok_or("missing function")?;
    assert_eq!(
        tests.masked_source_text(function.span()).as_deref(),
        masked.lines().last().map(str::trim_start)
    );
    assert_eq!(
        masked.split_whitespace().collect::<Vec<_>>().join(" "),
        "struct State { , pool: Pool } fn add( , id: Id) { save(id); }"
    );
    Ok(())
}

#[test]
fn masking_test_code_keeps_mixed_cfg_conditions() -> Result<(), Box<dyn std::error::Error>> {
    let text = "#[cfg(any(test, unix))] use axum::serve; #[cfg(not(test))] fn app() {}";
    let syntax = syn::parse_file(text)?;
    assert_eq!(TestCode::find(&syntax).mask(text), text);
    Ok(())
}

#[test]
fn hardcoded_bind_skips_port_zero_and_reports_the_first_remaining_bind_per_line() {
    let rule = metadata(hardcoded_bind::spec("APP02"));
    let file = source(
        r#"TcpListener::bind("0.0.0.0:0");
TcpListener::bind("127.0.0.1:0"); TcpListener::bind("127.0.0.1:8080"); TcpListener::bind("0.0.0.0:80");
SocketAddr::from(([0, 0, 0, 0], 0));
SocketAddr::from(([127, 0, 0, 1], 0u16));
SocketAddr::from(([0, 0, 0, 0], 8080u16));
SocketAddr::from(([127, 0, 0, 1], 0 + port));"#,
    );
    let findings = hardcoded_bind::check(&rule, file);
    assert_eq!(
        findings.into_iter().map(|d| d.span).collect::<Vec<_>>(),
        [(2, 35), (5, 1), (6, 1)]
            .map(|(line, column)| Some(SourceSpan::new(file.path, line, column)))
    );
}

#[test]
fn debug_macros_are_reported_only_where_production_code_invokes_them(
) -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(dbg_macro::spec("DBG"));
    let lines = |text: &str| -> syn::Result<Vec<_>> {
        let findings = dbg_macro::check(&rule, source(text), &syn::parse_file(text)?);
        Ok(findings
            .into_iter()
            .filter_map(|diagnostic| diagnostic.span.map(|span| span.line))
            .collect())
    };
    for (invocation, expected) in [
        ("dbg!(value);", 1),
        ("dbg ! [value];", 1),
        ("::std::dbg!(value);", 1),
        ("dbg!(dbg!(value));", 2),
        ("dbg!(\n    dbg!(value)\n);", 2),
        ("dbg!({ #[cfg(test)] dbg!(1); 2 });", 1),
        ("tokio::select! { v = next() => { std::dbg!(v); } }", 1),
        (r#"json!({ "id": dbg!(id) })"#, 1),
        ("// dbg!(value)", 0),
        ("/* dbg!(value) */", 0),
        (r##"call("dbg!(value)", r#"dbg!(value)"#);"##, 0),
        (r#"println!("dbg!(value)");"#, 0),
        ("stringify!(dbg!(value));", 0),
        ("info!(sql = stringify!(dbg!(value)));", 0),
        ("custom::dbg!(value);", 0),
        ("assert!(custom::dbg!(value));", 0),
        ("my_dbg!(value);", 0),
        ("dbg(value);", 0),
        ("#[cfg(test)] dbg!(value);", 0),
        ("#[cfg(test)] { dbg!(value); }", 0),
        (r#"#[cfg(feature = "debug")] dbg!(value);"#, 1),
        ("show!({ #[cfg(test)] dbg!(value); 1 });", 0),
        ("show!({ #[cfg(test)] log(); dbg!(value) });", 1),
        (
            "show!({ #[cfg(test)] let v: Result<u8, u8> = dbg!(value); 1 });",
            0,
        ),
        (
            "show!({ #[cfg(test)] if a { log(); } else { dbg!(value); } 1 });",
            0,
        ),
        (
            "show! { match v { #[cfg(test)] 1 => dbg!(1), _ => log() } }",
            0,
        ),
        (
            "show! { match v { #[cfg(test)] 1 => log(), _ => dbg!(2) } }",
            1,
        ),
        (
            "show!(match v { #[cfg(test)] E::P { id } => dbg!(id), _ => 1 });",
            0,
        ),
        (
            "show!(match v { #[cfg(test)] E::P { id } if id > 1 => { dbg!(id) } _ => 1 });",
            0,
        ),
        (
            "show!(match v { #[cfg(test)] 1 => if a { 1 } else { dbg!(2) }, _ => 1 });",
            0,
        ),
        (
            "show!(match v { #[cfg(test)] E::P { id } => id, _ => dbg!(1) });",
            1,
        ),
        (
            "cfg_if! { if #[cfg(test)] { dbg!(1); } else { log(); } }",
            0,
        ),
        (
            "cfg_if! { if #[cfg(test)] { log(); } else { dbg!(1); } }",
            1,
        ),
        (
            "cfg_if! { if #[cfg(unix)] { macro_rules! show { () => { dbg!(1) }; } } }",
            0,
        ),
    ] {
        let text = format!("fn run() {{ {invocation}\n }}");
        assert_eq!(lines(&text)?.len(), expected, "{invocation}");
    }
    assert_eq!(
        lines(
            "#[cfg(test)]\nmod tests { fn a() { dbg!(1); } }\n\
             #[tokio::test]\nasync fn b() { dbg!(2); }\n\
             macro_rules! show { ($v:expr) => { dbg!($v) }; }\n\
             #[cfg(test)]\nthread_local! { static A: u8 = dbg!(3); }\n\
             fn c() {\n    log(\n        dbg!(4),\n    );\n}\n\
             impl D { #[cfg(test)] const E: u8 = dbg!(5); }\n\
             trait F { #[cfg(test)] const G: u8 = dbg!(6); }\n\
             thread_local! { #[cfg(test)] static H: u8 = dbg!(7); static I: u8 = 8; }"
        )?,
        [10]
    );
    assert!(lines("#![cfg(test)]\nfn run() { dbg!(1); }")?.is_empty());
    Ok(())
}

#[test]
fn prints_are_reported_only_in_the_ranges_the_analyzer_marks_as_server_code(
) -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(debug_prints::spec("PRINT"));
    let file = source(
        r#"fn cli() {
    println!("result");
}
fn serve() {
    println!("listening"); eprintln!("ready");
    std::eprintln! { "failed" }
    print_table("println!(example)");
    dbg!(state);
    #[cfg(test)]
    println!("test");
}"#,
    );
    let syntax = syn::parse_file(file.text)?;
    assert!(debug_prints::check(&rule, file, &syntax, &[]).is_empty());
    let server = syntax.items[1].span();
    let findings = debug_prints::check(&rule, file, &syntax, &[server.start()..server.end()]);
    assert_eq!(
        findings.into_iter().map(|d| d.span).collect::<Vec<_>>(),
        [(5, 5), (5, 28), (6, 5)]
            .map(|(line, column)| Some(SourceSpan::new(file.path, line, column)))
    );
    Ok(())
}

#[test]
fn secret_diagnostics_preserve_source_lines_and_redact_values(
) -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(hardcoded_secret::spec("APP03"));
    let file = source("fn main() {\n    let password = \"sentinel-value\";\n}");
    let findings = hardcoded_secret::check(&rule, file, &syn::parse_file(file.text)?);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].span, Some(SourceSpan::new(file.path, 2, 20)));
    let json = serde_json::to_string(&findings)?;
    assert!(json.contains("APP03 hardcoded secret-like value"));
    assert!(!json.contains("sentinel-value"));
    let file = source(r#"fn main() { let password = "first"; let password = "second"; }"#);
    let findings = hardcoded_secret::check(&rule, file, &syn::parse_file(file.text)?);
    assert_eq!(findings.len(), 2);
    assert_ne!(findings[0].fingerprint, findings[1].fingerprint);
    Ok(())
}

#[test]
fn secret_checks_skip_only_explicit_test_contexts() -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(hardcoded_secret::spec("APP03"));
    let file = source(
        r#"#[cfg(test)]
mod fixtures {
    mod inner { const SECRET: &str = "nested"; }
    fn setup() { let password = "local"; }
}
#[test] fn sync() { credentials.token = "sync"; }
#[tokio::test(flavor = "current_thread")]
async fn asynchronous() { let _ = Auth { api_key: "async" }; }
#[cfg(test)] static TOKEN: &str = "static";
#[cfg(test)] fn helper() { let password = "helper"; }
#[cfg(test)] impl Auth { fn stub() { let token = "stub"; } }
#[cfg(any(test, feature = "server"))] const API_KEY: &str = "mixed";
#[cfg(not(test))] const PASSWORD: &str = "production";
#[other::test] fn unknown() { let token = "unknown"; }
mod tests { const TOKEN: &str = "name-only"; }
#[cfg(all(test, feature = "server"))] mod mocks { const SECRET: &str = "test"; }
fn configure() {
    #[cfg(test)] { let token = "test"; }
    #[cfg(test)] settings.password = "test";
    let _ = Auth { #[cfg(test)] token: "test", password: "production" };
    #[cfg(test)] configure(Auth { token: "test" });
    match input {
        #[cfg(test)] 1 => { let password = "test"; }
        _ => {}
    }
}
#[cfg(test,)] const SECRET: &str = "test";
async fn setup() {
    #[cfg(test)] configure(Auth { token: "test" }).await;
    #[cfg(test)] configure(Auth { password: "test" })?;
}"#,
    );
    let findings = hardcoded_secret::check(&rule, file, &syn::parse_file(file.text)?);
    assert_eq!(
        findings.into_iter().map(|d| d.span).collect::<Vec<_>>(),
        [(12, 61), (13, 42), (14, 43), (15, 33), (20, 58)]
            .map(|(line, column)| Some(SourceSpan::new(file.path, line, column)))
    );
    let file = source("#![cfg(test)]\nconst SECRET: &str = \"crate\";");
    assert!(hardcoded_secret::check(&rule, file, &syn::parse_file(file.text)?).is_empty());
    Ok(())
}

#[test]
fn secret_checks_require_both_metadata_role_and_matching_value(
) -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(hardcoded_secret::spec("APP03"));
    let count = |name: &str, value: &str| -> syn::Result<usize> {
        let text = format!(r#"const {name}: &str = "{value}";"#);
        Ok(hardcoded_secret::check(&rule, source(&text), &syn::parse_file(&text)?).len())
    };
    for (name, value) in [
        ("AUTH_TOKEN_HEADER", "x-client-auth-token"),
        ("TOKEN_HEADER_NAME", "X-Upload-Token"),
        ("token_url", "https://login.invalid/v1/token"),
        ("TOKEN_URL", "http://localhost:8080/token"),
        ("TOKEN_PREFIX", "qrx"),
        ("ACCESS_TOKEN_PREFIX", "dev_"),
        ("TOKEN_ERROR", "Invalid access token format."),
        (
            "TOKEN_FORMAT_ERROR",
            "The access token has an invalid format.",
        ),
    ] {
        assert_eq!(count(name, value)?, 0, "{name}");
        assert_eq!(count(name, "SYNTHETIC_7vL92")?, 1, "{name}");
        assert_eq!(count("ACCESS_TOKEN", value)?, 1, "{name}");
    }
    for (name, value) in [
        ("TOKEN_URL", "https://user:password@login.invalid/token"),
        ("TOKEN_URL", "https://login.invalid/token?key=synthetic"),
        ("TOKEN_HEADER", "x-A78_z-token"),
        ("TOKEN_PREFIX", "a9k"),
        ("TOKEN_FORMAT_ERROR", "SYNTHETIC 78"),
    ] {
        assert_eq!(count(name, value)?, 1, "{name}");
    }
    Ok(())
}

fn handler_findings(
    rule: HandlerRule,
    text: &str,
) -> Result<Vec<web_doctor_core::Diagnostic>, Box<dyn std::error::Error>> {
    let syntax = syn::parse_file(text)?;
    let handler = syntax.items.last().ok_or("missing handler")?.span();
    Ok(rule.check(
        &metadata(rule.spec("HANDLER")),
        source(text),
        &syntax,
        &[handler.start()..handler.end()],
        "Handler issue",
        "Use shared context.",
    ))
}

#[test]
fn handlers_report_each_call_at_its_path_or_method() -> Result<(), Box<dyn std::error::Error>> {
    let text = r#"use reqwest::Client as Http;
use sqlx::postgres::PgPoolOptions;
use std::env as vars;
async fn query() {
    Http :: new ();
    PgPoolOptions::new()
        .max_connections(4)
        .connect("postgres://private").await;
    vars::var("private")
        .expect ("private");
    result.unwrap().unwrap();
    if false { core::unimplemented!("private"); }
    std::panic! ["private"];
}"#;
    for (rule, positions) in [
        (HandlerRule::DatabasePool, vec![(8, 10)]),
        (HandlerRule::HttpClient, vec![(5, 5)]),
        (HandlerRule::Environment, vec![(9, 5)]),
        (HandlerRule::Unwrap, vec![(10, 10), (11, 12), (11, 21)]),
        (HandlerRule::Placeholder, vec![(12, 16)]),
        (HandlerRule::Panic, vec![(13, 5)]),
    ] {
        let findings = handler_findings(rule, text)?;
        assert_eq!(findings.len(), positions.len(), "{rule:?}");
        for (finding, (line, column)) in findings.iter().zip(positions) {
            assert_eq!(finding.message, "Handler issue");
            assert_eq!(finding.help, ["Use shared context."]);
            assert_eq!(
                finding.span,
                Some(SourceSpan::new("src/main.rs", line, column))
            );
            assert!(finding
                .fingerprint
                .starts_with("HANDLER:server:src/main.rs:query:"));
            assert_eq!(finding.evidence[0].kind, "handler");
            assert!(!finding.evidence[0].value.contains("private"));
        }
    }
    Ok(())
}

#[test]
fn handlers_ignore_text_test_code_and_other_items() -> Result<(), Box<dyn std::error::Error>> {
    let text = r#"fn startup() { reqwest::Client::new(); std::env::vars(); }
fn query() {
    // sqlx::PgPool::connect(url) std::env::var(key)
    fn helper() { reqwest::Client::new(); todo!() }
    const EXAMPLE: () = panic!();
    #[cfg(test)] let _ = reqwest::Client::new();
    #[cfg(test)] panic!("test");
    #[cfg(test)] { std::env::var("PORT").unwrap(); }
    stringify!(todo!());
    quote::quote!(panic!());
    custom::todo!();
    custom::panic!();
    format!("{}", { #[cfg(test)] result.unwrap(); 1 });
    "todo!() .unwrap() panic!( Client::new()"
}"#;
    for rule in [
        HandlerRule::DatabasePool,
        HandlerRule::HttpClient,
        HandlerRule::Environment,
        HandlerRule::Unwrap,
        HandlerRule::Placeholder,
        HandlerRule::Panic,
    ] {
        assert!(handler_findings(rule, text)?.is_empty(), "{rule:?}");
    }
    Ok(())
}

#[test]
fn handler_calls_inside_macros_keep_their_locations() -> Result<(), Box<dyn std::error::Error>> {
    let text = r#"mod todo {}
use crate::models::panic;
fn query() {
    json!({ "port": std::env::var("PORT").unwrap() });
    tokio::join!(async { reqwest::Client::builder().build() }, async { todo!() });
    tracing::info!("{}", std::env::var("MODE").unwrap());
    tokio::select! { _ = ready() => panic!("failed") }
    vec![read().unwrap(); std::env::var("N").unwrap().len()];
    debug_assert!(read().unwrap());
    json!({ "example": stringify!(panic!()) });
    macro_rules! todo { () => { "custom" } }
    todo!();
    core::todo!("real");
}"#;
    for (rule, lines) in [
        (HandlerRule::HttpClient, vec![5]),
        (HandlerRule::Environment, vec![4, 6, 8]),
        (HandlerRule::Unwrap, vec![4, 6, 8, 8, 9]),
        (HandlerRule::Placeholder, vec![5, 13]),
        (HandlerRule::Panic, vec![7]),
    ] {
        let actual = handler_findings(rule, text)?
            .into_iter()
            .filter_map(|finding| finding.span.map(|span| span.line))
            .collect::<Vec<_>>();
        assert_eq!(actual, lines, "{rule:?}");
    }
    Ok(())
}

#[test]
fn handler_macros_keep_bindings_in_scope() -> Result<(), Box<dyn std::error::Error>> {
    let text = r#"macro_rules! todo { () => { "custom" } }
mod api {
    use std::env::var;
    macro_rules! run { ($e:expr) => { $e } }
    fn query() {
        todo!();
        run!(std::env::var("IN").unwrap());
        external!(let var = item);
        var("OUT");
        std::todo!();
    }
}"#;
    let syntax = syn::parse_file(text)?;
    let syn::Item::Mod(module) = &syntax.items[1] else {
        return Err("missing module".into());
    };
    let (_, items) = module.content.as_ref().ok_or("missing items")?;
    let handler = items.last().ok_or("missing handler")?.span();
    let handlers = [handler.start()..handler.end()];
    for (rule, expected) in [
        (HandlerRule::Environment, vec![7, 9]),
        (HandlerRule::Unwrap, vec![7]),
        (HandlerRule::Placeholder, vec![10]),
    ] {
        let meta = metadata(rule.spec("HANDLER"));
        let lines = rule
            .check(&meta, source(text), &syntax, &handlers, "Issue", "Help")
            .into_iter()
            .filter_map(|finding| finding.span.map(|span| span.line))
            .collect::<Vec<_>>();
        assert_eq!(lines, expected, "{rule:?}");
    }
    Ok(())
}

#[test]
fn local_values_hide_environment_imports_only_in_scope() -> Result<(), Box<dyn std::error::Error>> {
    let text = r#"use std::env::{var as lookup, *};
fn var(_: &str) {}
fn query() {
    var("local");
    let _ = |lookup: fn(&str)| lookup("local");
    match source { Some(lookup) => lookup("local"), None => () }
    {
        let lookup = lookup("real").map(|_| |_: &str| ()).unwrap();
        lookup("local");
    }
    #[cfg(test)] let lookup = mock;
    lookup("real");
    if let Some(lookup) = source { lookup("local"); } else { lookup("real"); }
    for lookup in sources { lookup("local"); }
    while let Some(lookup) = sources.pop() { lookup("local"); }
    lookup("real");
}"#;
    let findings = handler_findings(HandlerRule::Environment, text)?;
    let lines = findings
        .into_iter()
        .filter_map(|d| d.span.map(|s| s.line))
        .collect::<Vec<_>>();
    assert_eq!(lines, [8, 12, 13, 16]);
    Ok(())
}

#[test]
fn handlers_require_evidence_for_the_callee() -> Result<(), Box<dyn std::error::Error>> {
    use HandlerRule::{DatabasePool, Environment, HttpClient, Panic, Placeholder, Unwrap};
    for (rule, body, expected) in [
        (DatabasePool, "use sqlx::{postgres::*, *}; PgPool::connect(url);", 1),
        (HttpClient, "use reqwest::{blocking::*, *}; Client::new();", 0),
        (HttpClient, "use reqwest::*; Client::default(); ClientBuilder::new().build(); reqwest::blocking::ClientBuilder::default();", 3),
        (
            DatabasePool,
            "use sqlx::*;
             PgPool::connect(url);
             MySqlPool::connect_with(opts);
             SqlitePool::connect_lazy(url);
             Pool::<Db>::connect_lazy_with(opts);",
            4,
        ),
        (
            DatabasePool,
            "use sqlx::sqlite::*; SqlitePoolOptions::new().connect_lazy(url);",
            1,
        ),
        (
            DatabasePool,
            "sqlx::postgres::PgPoolOptions::new();
             sqlx::PgPool::connect;
             other::Pool::connect(url);
             Pool::connect(url);",
            0,
        ),
        (
            HttpClient,
            "use reqwest::Client; { struct Client; Client::new(); } Client::builder().build();",
            1,
        ),
        (
            HttpClient,
            "Client::new(); other::Client::new(); reqwest::Client::new;",
            0,
        ),
        (
            HttpClient,
            "type Client = reqwest::blocking::Client; Client::new();",
            1,
        ),
        (
            Environment,
            "use std::env::{var as read, var_os, vars, vars_os};
             read(key); var_os(key); vars(); vars_os();",
            4,
        ),
        (
            Environment,
            "env::var(key); other::env::var(key); std::env::var;",
            0,
        ),
        (
            Unwrap,
            "value.unwrap_or(1); value.unwrap(1); value.expect();",
            0,
        ),
        (
            Unwrap,
            r#"println!("{}", async { result.unwrap() }.await);"#,
            1,
        ),
        (
            Placeholder,
            r#"let run = || todo!("later"); format!("{}", std::todo!());"#,
            2,
        ),
        (Panic, r#"let _ = core::panic! { "oops" };"#, 1),
    ] {
        let text = format!("fn query() {{ {body} }}");
        assert_eq!(handler_findings(rule, &text)?.len(), expected, "{body}");
    }
    for text in [
        "use reqwest::Client; fn query<Client>() { Client::new(); }",
        "mod reqwest {} fn query() { reqwest::Client::new(); }",
        "#[test] fn query() { reqwest::Client::new(); }",
    ] {
        assert!(handler_findings(HttpClient, text)?.is_empty(), "{text}");
    }
    Ok(())
}

#[test]
fn handler_selection_requires_the_exact_function_span() -> Result<(), Box<dyn std::error::Error>> {
    let text = "fn query() { todo!() } mod api { fn query() { todo!() } }";
    let syntax = syn::parse_file(text)?;
    let syn::Item::Mod(module) = &syntax.items[1] else {
        return Err("missing module".into());
    };
    let (_, items) = module.content.as_ref().ok_or("missing items")?;
    let selected = items[0].span();
    let rule = HandlerRule::Placeholder;
    let meta = metadata(rule.spec("HANDLER"));
    let check = |range| rule.check(&meta, source(text), &syntax, &[range], "Issue", "Help");
    let findings = check(selected.start()..selected.end());
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].span,
        Some(SourceSpan::new("src/main.rs", 1, 47))
    );
    assert!(check(selected.start()..module.span().end()).is_empty());
    assert!(check(module.span().start()..selected.end()).is_empty());
    Ok(())
}

fn untimed_client_lines(text: &str) -> syn::Result<Vec<usize>> {
    let meta = metadata(reqwest_client_without_timeout::spec("CLIENT"));
    let syntax = syn::parse_file(text)?;
    let findings = reqwest_client_without_timeout::check(&meta, source(text), &syntax);
    Ok(findings
        .into_iter()
        .filter_map(|finding| finding.span.map(|span| span.line))
        .collect())
}

fn untimed_clients_in(items: &str, body: &str) -> syn::Result<usize> {
    let body = body.replace("NEW", "reqwest::Client::builder()");
    Ok(untimed_client_lines(&format!("{items}\nfn run() {{ {body} }}"))?.len())
}

#[test]
fn client_timeouts_resolve_reqwest_names() -> Result<(), Box<dyn std::error::Error>> {
    let build = "Client::builder().build();";
    for (items, body) in [
        ("", "reqwest::Client::builder().build();"),
        ("", "::reqwest::ClientBuilder::default().build();"),
        ("use reqwest::Client;", build),
        ("use reqwest::*;", "ClientBuilder::new().build();"),
        (
            "use reqwest::{self as http};",
            "http::Client::builder().build();",
        ),
        (
            "use reqwest as http; use http::Client as Web;",
            "Web::builder().build();",
        ),
        ("type Web = reqwest::Client;", "Web::builder().build();"),
        (
            "use reqwest::Client; type Web = Client;",
            "use local::Client; Web::builder().build();",
        ),
        (
            "struct Client;",
            "use reqwest::Client; Client::builder().build();",
        ),
        (
            "use reqwest::Client;",
            "{ struct Client; } Client::builder().build();",
        ),
        (
            "#[cfg(test)] use fake::Client; #[cfg(not(test))] use reqwest::Client;",
            build,
        ),
        (
            "mod inner { use reqwest::Client; fn run() { Client::builder().build(); } }",
            "",
        ),
    ] {
        assert_eq!(untimed_clients_in(items, body)?, 1, "{items} {body}");
    }
    for (items, body) in [
        ("struct OtherClient;", "OtherClient::builder().build();"),
        ("struct Client;", build),
        ("mod reqwest {}", "reqwest::Client::builder().build();"),
        ("use reqwest::*; struct Client;", build),
        ("use reqwest::*; enum Client {}", build),
        ("use reqwest::*; union Client { a: u8 }", build),
        ("use reqwest::*; trait Client {}", build),
        (
            "use reqwest::Client;",
            "struct Client; Client::builder().build();",
        ),
        (
            "use reqwest::Client; fn f<Client: Widget>() { Client::builder().build(); }",
            "",
        ),
        (
            "use reqwest::Client; impl<Client: Widget> App<Client> { fn f() { Client::builder().build(); } }",
            "",
        ),
        (
            "use reqwest::Client; impl App { fn f<Client: Widget>() { Client::builder().build(); } }",
            "",
        ),
        (
            "use reqwest::Client; trait Connect<Client: Widget> { fn f() { Client::builder().build(); } }",
            "",
        ),
        (
            "use reqwest::Client; trait Connect { fn f<Client: Widget>() { Client::builder().build(); } }",
            "",
        ),
        (
            "type Web = local::Client;",
            "use reqwest as local; Web::builder().build();",
        ),
        (
            "use reqwest_middleware::ClientBuilder;",
            "ClientBuilder::new(client).build();",
        ),
        (
            "#[cfg(a)] use reqwest::Client; #[cfg(not(a))] use fake::Client;",
            build,
        ),
        (
            "use reqwest::Client; mod inner { fn run() { Client::builder().build(); } }",
            "",
        ),
        ("", "reqwest::blocking::Client::builder().build();"),
        ("use reqwest::blocking::Client;", build),
    ] {
        assert_eq!(untimed_clients_in(items, body)?, 0, "{items} {body}");
    }
    Ok(())
}

#[test]
fn client_timeouts_follow_each_builder() -> Result<(), Box<dyn std::error::Error>> {
    for body in [
        "NEW.connect_timeout(limit).read_timeout(limit).build();",
        "NEW.build()?.get(url).timeout(limit);",
        "let _ = Some(NEW.build());",
        "dbg!(NEW.build());",
        "let slow = NEW; let fast = NEW.timeout(limit); fast.build(); slow.build();",
        "let b = NEW; if let Ok(b) = b.build() {}",
        "let b = NEW; if let Some(b) = existing { b } else { b.build() }",
        "let b = NEW; let b = match proxy { Some(p) => b.proxy(p), None => b }; b.build();",
        "let mut b = NEW; for cert in certs { b = b.add_root_certificate(cert); } b.build();",
        "let b = NEW; let f = |b: Url| b.host(); b.build();",
        "let b = NEW; stringify!(b.timeout(limit)); b.build();",
        "let b; if fast { b = NEW.timeout(limit); } else { b = NEW; } b.build();",
        "let b = if fast { NEW.timeout(limit) } else { NEW }; b.build();",
        "let mut b = NEW; b = NEW.no_proxy(); b.build();",
        "let mut b; if fast { b = NEW; } else { b = NEW; b = b.timeout(limit); } b.build();",
        "let mut b = NEW.timeout(limit); if fast { b = NEW; } else { b = b.timeout(limit); } b.build();",
        "let mut b = NEW; match mode { A => b = NEW, B => b = b.timeout(limit) } b.build();",
        "let mut b = NEW; if fast { b = NEW.timeout(limit); } b.build();",
        "let b = NEW; { let mut b = other; b = NEW.timeout(limit); b.build(); } b.build();",
        "let b = NEW; eprintln!(\"{:?}\", b); log(&b); b.build();",
        "(if fast { NEW.timeout(limit) } else { NEW }).build();",
        "let b; #[cfg(unix)] { b = NEW; } #[cfg(not(unix))] { b = NEW.timeout(limit); } b.build();",
        "let b; #[cfg(unix)] b = NEW; #[cfg(not(unix))] b = NEW.timeout(limit); b.build();",
        "#[cfg(unix)] let b = NEW; #[cfg(not(unix))] let b = NEW.timeout(limit); b.build();",
        "let mut b = NEW; let Some(p) = proxy else { b = NEW.timeout(limit); return b.build(); }; b.proxy(p).build();",
        "let mut b = NEW.timeout(limit); for e in all { let Some(p) = e else { b = NEW; break; }; b = b.proxy(p); } b.build();",
        "let mut b = NEW.timeout(limit); for e in all { let Some(p) = e else { b = NEW; continue; }; b = b.proxy(p); } b.build();",
        "let b = NEW; b.build(); #[cfg(extra)] let b = NEW; #[cfg(extra)] let c = b.timeout(limit).build();",
        "let mut b = NEW; b.build(); #[cfg(extra)] { b = NEW; } #[cfg(extra)] let c = b.timeout(limit).build();",
        "#[cfg(a)] let b = NEW; #[cfg(a)] let c = b.build(); #[cfg(not(a))] let b = NEW; #[cfg(not(a))] let c = b.timeout(limit).build();",
    ] {
        assert_eq!(untimed_clients_in("", body)?, 1, "{body}");
    }
    for body in [
        "NEW;",
        "NEW.timeout(limit).build();",
        "configure(NEW).build();",
        "let mut b = NEW; b = configure(b); b.build();",
        "let mut b = NEW; if slow { b = configure(b); } b.build();",
        "let b = NEW; let b = match limit { Some(t) => configure(b, t), None => b }; b.build();",
        "let mut b = NEW; for hook in hooks { b = hook.apply(b); } b.build();",
        "let mut b = NEW; if slow { b = b.timeout(limit); } b.build();",
        "let b = NEW; let b = match limit { Some(t) => b.timeout(t), None => b }; b.build();",
        "let mut b = NEW; if fast { b = NEW.timeout(a); } else { b = NEW.timeout(c); } b.build();",
        "let mut b = NEW; configure(&mut b); b.build();",
        "let b = NEW; #[cfg(unix)] let b = b.timeout(limit); b.build();",
        "let b = NEW; match limit { Some(t) => b.timeout(t).build(), None => b.build() };",
        "let b = NEW; match limit { None => b.build(), Some(t) => b.timeout(t).build() };",
        "let b = NEW; #[cfg(a)] let c = b.build(); #[cfg(not(a))] let c = b.timeout(limit).build();",
        "let b = NEW; #[cfg(a)] let c = b.timeout(limit).build(); #[cfg(not(a))] let c = b.build();",
        "let b = NEW; let f = |b: Widget| b.build();",
        "stringify!(NEW.build());",
        "std::stringify!(NEW.build());",
        "// NEW.build()\n",
        "let text = \"NEW.build()\";",
    ] {
        assert_eq!(untimed_clients_in("", body)?, 0, "{body}");
    }
    Ok(())
}

#[test]
fn client_timeouts_cover_production_items_only() -> Result<(), Box<dyn std::error::Error>> {
    let build = "{ reqwest::Client::builder().build(); }";
    let text = format!(
        "static CLIENT: LazyLock<Client> = LazyLock::new(|| {build});
        impl App {{
            fn new() {build}
            const NEW: fn() = || {build};
            #[cfg(test)] fn fake() {build}
            #[cfg(test)] const FAKE: fn() = || {build};
        }}
        trait Connect {{
            fn connect() {build}
            const CONNECT: fn() = || {build};
            #[cfg(test)] fn fake() {build}
            #[cfg(test)] const FAKE: fn() = || {build};
        }}
        fn run() {{
            #[cfg(test)] let client = {build};
            #[cfg(test)] assert!({build});
            App {{ #[cfg(test)] client: {build} }};
            App {{ client: {build} }};
            match mode {{ #[cfg(test)] Mode::Test => {build} }}
        }}
        #[test] fn case() {build}
        #[cfg(test)] mod tests {{ fn helper() {build} }}"
    );
    assert_eq!(untimed_client_lines(&text)?, [1, 3, 4, 9, 10, 18]);
    assert!(untimed_client_lines(&format!("#![cfg(test)]\nfn run() {build}"))?.is_empty());

    let meta = metadata(reqwest_client_without_timeout::spec("CLIENT"));
    let text = "fn run() { reqwest::Client::builder().build(); }";
    let findings =
        reqwest_client_without_timeout::check(&meta, source(text), &syn::parse_file(text)?);
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].span,
        Some(SourceSpan::new("src/main.rs", 1, 12))
    );
    Ok(())
}

#[test]
fn deployment_checks_distinguish_debug_and_release_images() {
    let image = metadata(docker_latest::spec("IMAGE"));
    let build = metadata(docker_debug_build::spec("BUILD"));
    let text = "FROM rust:latest\nRUN cargo build";
    let release = "FROM rust:1.91\nRUN cargo build --release";
    for file in [
        "Dockerfile",
        "services/api/Dockerfile",
        "services/web/Dockerfile",
    ] {
        let path = Utf8Path::new(file);
        let tags = docker_latest::check(&image, path, text);
        let builds = docker_debug_build::check(&build, path, text);
        assert_eq!(tags.len(), 1);
        assert_eq!(builds.len(), 1);
        assert_eq!(tags[0].span, Some(SourceSpan::new(path, 1, 1)));
        assert_eq!(builds[0].span, Some(SourceSpan::new(path, 2, 1)));
        assert_eq!(tags[0].fingerprint, format!("IMAGE:{file}:1"));
        assert_eq!(builds[0].fingerprint, format!("BUILD:{file}:2"));
        assert!(docker_latest::check(&image, path, release).is_empty());
        assert!(docker_debug_build::check(&build, path, release).is_empty());
    }
}

#[test]
fn docker_debug_build_reports_each_offending_source_line_once() {
    let build = metadata(docker_debug_build::spec("BUILD"));
    let path = Utf8Path::new("api/Dockerfile");
    let text = r#"RUN cargo build --release && \
    cargo build && cargo build --profile dev
RUN echo 'skip && cargo build' # && cargo build
RUN cargo build # --release
RUN cargo build --profile \
    release
RUN cargo build&&cargo build -r
"#;
    let builds = docker_debug_build::check(&build, path, text);
    assert_eq!(
        builds
            .iter()
            .map(|d| d.fingerprint.as_str())
            .collect::<Vec<_>>(),
        [
            "BUILD:api/Dockerfile:2",
            "BUILD:api/Dockerfile:4",
            "BUILD:api/Dockerfile:7"
        ]
    );
}

#[test]
fn cargo_checks_accept_application_and_dependency_facts_from_any_analyzer() {
    let lock = metadata(missing_lockfile::spec("LOCK"));
    assert_eq!(
        missing_lockfile::check(&lock, Lockfile::Missing, ["api", "worker"]).len(),
        2
    );
    assert!(missing_lockfile::check(&lock, Lockfile::Present, ["api"]).is_empty());
    let resolver = metadata(workspace_resolver::spec("RESOLVER"));
    assert_eq!(workspace_resolver::check(&resolver, None).len(), 1);
    assert!(workspace_resolver::check(&resolver, Some("3")).is_empty());
    let versions = metadata(duplicate_runtime_crates::spec("VERSIONS"));
    let mixed = BTreeSet::from(["1.0.0".into(), "2.0.0".into()]);
    let compatible = BTreeSet::from(["1.0.0".into(), "1.1.0".into()]);
    let results =
        duplicate_runtime_crates::check(&versions, [("runtime", &mixed), ("library", &compatible)]);
    assert_eq!(results.len(), 1);
    assert!(results[0].message.contains("`runtime`"));
}

#[test]
fn tracing_checks_all_sources_of_the_selected_package() {
    let meta = metadata(missing_tracing_subscriber::spec("TRACE"));
    assert!(missing_tracing_subscriber::check(&meta, "api", ["fn main() {}"]).is_some());
    assert!(missing_tracing_subscriber::check(
        &meta,
        "api",
        ["fn main() {}", "tracing_subscriber::fmt::init();"]
    )
    .is_none());
}

#[test]
fn suppression_checks_keep_the_original_rule_id_in_the_message() {
    let directives = [Suppression {
        file: "src/api.rs".into(),
        start_line: 4,
        end_line: 4,
        rule_id: "CLIENT".into(),
        reason: None,
        used: false,
    }];
    let reason = metadata(suppression_missing_reason::spec("REASON"));
    let mut config = SuppressionConfig::default();
    let findings = suppression_missing_reason::check(&reason, &config, &directives);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].message.contains("CLIENT"));
    config.require_reason = false;
    assert!(suppression_missing_reason::check(&reason, &config, &directives).is_empty());
    let unused = metadata(unused_suppression::spec("UNUSED"));
    assert!(unused_suppression::check(&unused, &directives[0])
        .message
        .contains("CLIENT"));
}

#[test]
fn unparsed_files_are_located_where_the_parser_stopped() -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(unparsed_source::spec("SYNTAX"));
    for (text, line, column) in [
        ("fn a() {}\nfn é() { let = 3; }\n", 2, 14),
        ("fn a() {}\nfn b( {\n", 2, 7),
        ("}", 1, 1),
        ("fn a() {}\n\nfn b()\n\n", 3, 7),
    ] {
        let error = syn::parse_file(text)
            .err()
            .ok_or("the text should not parse")?;
        let finding = unparsed_source::check(&rule, source(text), &error);
        assert_eq!(
            finding.span,
            Some(SourceSpan::new("src/main.rs", line, column)),
            "{text}"
        );
        assert_eq!(finding.package.as_deref(), Some("server"));
        assert!(finding.message.contains(&error.to_string()), "{text}");
        assert!(finding.help.iter().any(|help| help.contains("SYNTAX")));
    }
    Ok(())
}
