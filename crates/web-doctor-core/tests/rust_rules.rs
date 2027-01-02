#![cfg(feature = "rust-rules")]
#![expect(
    clippy::disallowed_methods,
    reason = "each test parses its own source text"
)]

use camino::Utf8Path;
use syn::spanned::Spanned;
use web_doctor_core::rust_rules::{
    dbg_macro,
    missing_lockfile::{self, Lockfile},
    suppression_missing_reason, unparsed_source, unused_suppression, HandlerRule, Source, TestCode,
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
fn debug_checks_skip_only_explicit_test_contexts() -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(dbg_macro::spec("APP03"));
    let file = source(
        r#"#[cfg(test)]
mod fixtures {
    mod inner { const SECRET: u8 = dbg!(1); }
    fn setup() { let password = dbg!(1); }
}
#[test] fn sync() { credentials.token = dbg!(1); }
#[tokio::test(flavor = "current_thread")]
async fn asynchronous() { let _ = Auth { api_key: dbg!(1) }; }
#[cfg(test)] static TOKEN: u8 = dbg!(1);
#[cfg(test)] fn helper() { let password = dbg!(1); }
#[cfg(test)] impl Auth { fn stub() { let token = dbg!(1); } }
#[cfg(any(test, feature = "server"))] const API_KEY: u8 = dbg!(1);
#[cfg(not(test))] const PASSWORD: u8 = dbg!(1);
#[other::test] fn unknown() { let token = dbg!(1); }
mod tests { const TOKEN: u8 = dbg!(1); }
#[cfg(all(test, feature = "server"))] mod mocks { const SECRET: u8 = dbg!(1); }
fn configure() {
    #[cfg(test)] { let token = dbg!(1); }
    #[cfg(test)] settings.password = dbg!(1);
    let _ = Auth { #[cfg(test)] token: dbg!(1), password: dbg!(1) };
    #[cfg(test)] configure(Auth { token: dbg!(1) });
    match input {
        #[cfg(test)] 1 => { let password = dbg!(1); }
        _ => {}
    }
}
#[cfg(test,)] const SECRET: u8 = dbg!(1);
async fn setup() {
    #[cfg(test)] configure(Auth { token: dbg!(1) }).await;
    #[cfg(test)] configure(Auth { password: dbg!(1) })?;
}"#,
    );
    let findings = dbg_macro::check(&rule, file, &syn::parse_file(file.text)?);
    assert_eq!(
        findings.into_iter().map(|d| d.span).collect::<Vec<_>>(),
        [(12, 59), (13, 40), (14, 43), (15, 31), (20, 59)]
            .map(|(line, column)| Some(SourceSpan::new(file.path, line, column)))
    );
    let file = source("#![cfg(test)]\nconst SECRET: u8 = dbg!(1);");
    assert!(dbg_macro::check(&rule, file, &syn::parse_file(file.text)?).is_empty());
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
    load().await.expect ("private").unwrap();
    if false { core::unimplemented!("private"); }
    std::panic! ["private"];
}"#;
    for (rule, positions) in [
        (HandlerRule::DatabasePool, vec![(8, 10)]),
        (HandlerRule::HttpClient, vec![(5, 5)]),
        (HandlerRule::Unwrap, vec![(11, 18)]),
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
    #[cfg(test)] { load(std::env::var("PORT")).await.unwrap(); }
    stringify!(todo!());
    quote::quote!(panic!());
    custom::todo!();
    custom::panic!();
    format!("{}", { #[cfg(test)] load().await.unwrap(); 1 });
    "todo!() .unwrap() panic!( Client::new()"
}"#;
    for rule in [
        HandlerRule::DatabasePool,
        HandlerRule::HttpClient,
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
    json!({ "port": std::env::var("PORT").unwrap(), "user": read().await.unwrap() });
    tokio::join!(async { reqwest::Client::builder().build() }, async { todo!() });
    tracing::info!("{}", std::env::var("MODE").unwrap());
    tokio::select! { _ = ready() => panic!("failed") }
    vec![read().await.unwrap(); std::env::var("N").unwrap().len()];
    debug_assert!(read().await.unwrap());
    json!({ "example": stringify!(panic!()) });
    macro_rules! todo { () => { "custom" } }
    todo!();
    core::todo!("real");
}"#;
    for (rule, lines) in [
        (HandlerRule::HttpClient, vec![5]),
        (HandlerRule::Unwrap, vec![4, 8, 9]),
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
        run!(load(std::env::var("IN")).await.unwrap());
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
fn handlers_require_evidence_for_the_callee() -> Result<(), Box<dyn std::error::Error>> {
    use HandlerRule::{DatabasePool, HttpClient, Panic, Placeholder, Unwrap};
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
            Unwrap,
            "load().await.unwrap_or(1); load().await.unwrap(1); load().await.expect();",
            0,
        ),
        (
            Unwrap,
            r#"println!("{}", async { load().await.unwrap() }.await);"#,
            1,
        ),
        (
            Unwrap,
            r#"store.get(id).await.map_err(wrap).unwrap(); (file.read(buf).await).expect("read");"#,
            2,
        ),
        (
            Unwrap,
            "value.unwrap(); task.await.unwrap(); tokio::spawn(run()).await.unwrap();
             state.lock().await.unwrap(); state.write().await.unwrap();
             permits.acquire().await.unwrap(); tasks.join_next().await.unwrap();
             tokio::spawn(async { load().await.unwrap() });",
            0,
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

fn clients_in(items: &str, body: &str) -> Result<usize, Box<dyn std::error::Error>> {
    let text = format!("{items}\nfn run() {{ {body} }}");
    Ok(handler_findings(HandlerRule::HttpClient, &text)?.len())
}

#[test]
fn clients_resolve_reqwest_names() -> Result<(), Box<dyn std::error::Error>> {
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
    ] {
        assert_eq!(clients_in(items, body)?, 1, "{items} {body}");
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
    ] {
        assert_eq!(clients_in(items, body)?, 0, "{items} {body}");
    }
    Ok(())
}

#[test]
fn missing_lockfile_is_reported_for_each_application() {
    let lock = metadata(missing_lockfile::spec("LOCK"));
    assert_eq!(
        missing_lockfile::check(&lock, Lockfile::Missing, ["api", "worker"]).len(),
        2
    );
    assert!(missing_lockfile::check(&lock, Lockfile::Present, ["api"]).is_empty());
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
