#[path = "support/lockfile.rs"]
mod lockfile;

use std::error::Error;
use std::fs;

use axum_doctor::{run_check, Diagnostic, ScanOptions, Severity};
use camino::Utf8PathBuf;
use lockfile::lock_dependencies;

type TestResult = Result<(), Box<dyn Error>>;

fn scan(source: &str, rules: &str) -> Result<Diagnostic, Box<dyn Error>> {
    scan_files(source, rules, &[])
}

fn scan_files(
    source: &str,
    rules: &str,
    modules: &[(&str, &str)],
) -> Result<Diagnostic, Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/lib.rs"), source)?;
    for (file, contents) in modules {
        fs::write(root.join("src").join(file), contents)?;
    }
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = 'service'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n",
    )?;
    fs::write(
        root.join("axum-doctor.toml"),
        format!("version = 1\n[rules]\nAXD6002.enabled = true\n{rules}"),
    )?;
    lock_dependencies(root.as_std_path())?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        ..ScanOptions::default()
    })?;
    let mut clients = report.diagnostics.into_iter().filter(|d| d.id == "AXD6002");
    let finding = clients.next().ok_or("missing AXD6002")?;
    assert!(clients.next().is_none(), "extra AXD6002 in {source}");
    Ok(finding)
}

const HANDLER: &str = r#"
async fn fetch() {
    let client = reqwest::Client::builder().build()?;
    let response = client.get(URL).send().await?;
    let data = response.text().await?;
}
"#;

const ROUTER: &str = r#"
fn app() -> Router {
    Router::new().route("/", get(fetch)).layer(TimeoutLayer::new(LIMIT))
}
"#;

#[test]
fn shared_handlers_need_coverage_in_each_binary_and_library() -> TestResult {
    let covered = format!(
        "mod api; {}",
        ROUTER.replace("get(fetch)", "get(api::fetch)")
    );
    let uncovered = covered.replace(".layer(TimeoutLayer::new(LIMIT))", "");
    let handler = HANDLER.replace("async fn", "pub async fn");
    for (main, expected) in [(&covered, Severity::Info), (&uncovered, Severity::Warn)] {
        let finding = scan_files(&covered, "", &[("api.rs", &handler), ("main.rs", main)])?;
        assert_eq!(finding.severity, expected);
    }
    Ok(())
}

#[test]
fn only_the_default_severity_and_message_change() -> TestResult {
    let source = format!("{HANDLER}{ROUTER}");
    let covered = scan(&source, "AXD3003 = 'off'")?;
    let uncovered = scan(&source.replace(".layer(TimeoutLayer::new(LIMIT))", ""), "")?;
    assert_eq!(covered.severity, Severity::Info);
    assert_eq!(uncovered.severity, Severity::Warn);
    assert_eq!(covered.fingerprint, uncovered.fingerprint);
    assert_eq!(covered.span, uncovered.span);
    assert_eq!(
        scan(&source, "AXD6002.severity = 'error'")?.severity,
        Severity::Error
    );
    Ok(())
}

#[test]
fn an_awaited_body_can_be_returned_as_data() -> TestResult {
    let source = format!(
        r#"
        async fn fetch() -> reqwest::Result<String> {{
            let client = reqwest::Client::builder().build()?;
            client.post(URL).body("hello").send().await?.text().await
        }}
        {ROUTER}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Info);
    Ok(())
}

#[test]
fn keep_warning_when_work_can_outlive_the_handler() -> TestResult {
    for usage in [
        "send_elsewhere(&client).await;",
        "let _ = tokio::spawn(client.get(URL).send()).await;",
        "let copy = client.clone(); let _ = copy.get(URL).send().await;",
        "let r = client.get(URL).send().await?; tokio::spawn(async move { r.bytes().await });",
        "client.get(URL).send().await",
        "let r = client.get(URL).send().await?; Body::from_stream(r.bytes_stream())",
        "let _ = client.custom().send().await;",
        "tokio::spawn(async move { r#client.get(URL).send().await });",
        "let response = client.get(URL).send().await?; spawn(async move { r#response.bytes().await });",
    ] {
        let source = format!("async fn fetch() {{ let client = reqwest::Client::builder().build()?; {usage} }}{ROUTER}");
        assert_eq!(scan(&source, "")?.severity, Severity::Warn, "{usage}");
    }
    Ok(())
}

#[test]
fn a_module_without_functions_can_still_export_a_worker_callback() -> TestResult {
    let source = format!("mod worker;{HANDLER}{ROUTER}");
    let callback = "pub static JOB: fn() -> Job = crate::fetch;";
    let finding = scan_files(&source, "", &[("worker.rs", callback)])?;
    assert_eq!(finding.severity, Severity::Warn);
    Ok(())
}

#[test]
fn every_reference_must_be_a_covered_route() -> TestResult {
    for other in [
        "fn other() -> Router { Router::new().fallback(fetch) }",
        "async fn worker() { tokio::spawn(fetch()); }",
        "impl Job for &Worker { async fn run(self) { fetch().await; } }",
        "fn outer() { impl Worker { async fn work() { fetch().await; } } }",
        "fn outer() { mod local { async fn work() { crate::fetch().await; } } }",
        "fn other() -> Router { Router::new().route(\"/\", get(r#fetch)) }",
        "fn other() -> Router { Router::new().route(\"/\", get(fetch)).layer(unknown()) }",
        "fn other() -> Router { Router::new().route(\"/\", get(fetch)).layer(RequestBodyTimeoutLayer::new(LIMIT)) }",
    ] {
        let source = format!("{HANDLER}{ROUTER}{other}");
        assert_eq!(scan(&source, "")?.severity, Severity::Warn, "{other}");
    }
    let source = format!(
        r#"{HANDLER}
        async fn run() {{
            let app = Router::new().route("/", get(fetch));
            axum::serve(a, app.clone().layer(TimeoutLayer::new(LIMIT))).await;
            axum::serve(b, app).await;
        }}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Warn);
    Ok(())
}

#[test]
fn a_handler_layer_covers_only_the_registered_function() -> TestResult {
    let source = format!(
        r#"{HANDLER}
        fn app() -> Router {{
            Router::new().route("/", get(fetch.layer(TimeoutLayer::new(LIMIT))))
        }}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Info);
    for shadow in [
        "fn app(fetch: H) -> Router {",
        "fn app() -> Router { let fetch = || async {};",
    ] {
        let shadowed = source.replace("fn app() -> Router {", shadow);
        assert_eq!(scan(&shadowed, "")?.severity, Severity::Warn);
    }
    Ok(())
}

#[test]
fn an_escaped_router_factory_can_bypass_the_layer() -> TestResult {
    let source = format!(
        r#"{HANDLER}
        fn raw() -> Router {{ Router::new().route("/", get(fetch)) }}
        pub fn app() -> Router {{ raw().layer(TimeoutLayer::new(LIMIT)) }}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Info);
    for usage in [
        "fn other() { start(raw); }",
        "static FACTORY: fn() -> Router = raw;",
        "fn other() { let r = raw(); start(&r); }",
        "fn other() { let mut r = raw(); start(&mut r); }",
        "fn other() { ext::start(app(), raw()); }",
        "fn other(x: bool) { if x { let _s = launch(raw()); return; } }",
        "fn other() { let r = raw(); start!(r); }",
    ] {
        assert_eq!(
            scan(&format!("{source}{usage}"), "")?.severity,
            Severity::Warn,
            "{usage}"
        );
    }
    Ok(())
}

#[test]
fn method_routers_can_be_served_without_the_outer_router() -> TestResult {
    let source = format!(
        r#"{HANDLER}
        fn method() -> MethodRouter {{ get(fetch) }}
        pub fn app() -> Router {{
            Router::new().route("/", method()).layer(TimeoutLayer::new(LIMIT))
        }}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Info);
    for usage in [
        "fn other() { start(method()); }",
        "fn other() { start(method); }",
        "fn other() -> Router { Router::new().fallback(method()) }",
        "fn other() -> Router { Router::new().fallback_service(method()) }",
        r#"fn other() -> Router { Router::new().route("/", get_service(method())) }"#,
        r#"fn other() -> Router { Router::new().route("/", get(method())) }"#,
        r#"fn other() -> Router { Router::new().route("/", post(submit).get(method())) }"#,
        "async fn worker(req: Request) { let _ = method().oneshot(req).await; }",
        "async fn worker(req: Request) { let mut r = method(); r.call(req).await; }",
        "fn other() { from_fn(|req, next| async move { method().oneshot(req).await }); }",
        "fn other() { from_fn_with_state(method(), middleware); }",
        "fn other() { ServiceBuilder::new().map_request(|r| { spawn(method().oneshot(r)); }); }",
        "fn other() { ServiceBuilder::new().service_fn(|r| method().oneshot(r)); }",
        r#"fn other() -> Router { Router::new().route("/", post(submit).get_service(method())) }"#,
        "async fn other() { axum::serve(l, method().into_make_service()).await; }",
    ] {
        assert_eq!(
            scan(&format!("{source}{usage}"), "")?.severity,
            Severity::Warn,
            "{usage}"
        );
    }
    Ok(())
}

#[test]
fn a_block_import_can_shadow_a_local_function() -> TestResult {
    for (usage, expected) in [
        ("fetch().await;", Severity::Info),
        ("{ use crate::fetch; } fetch().await;", Severity::Info),
        ("{ use crate::*; } fetch().await;", Severity::Info),
        ("{ use crate::fetch; fetch().await; }", Severity::Warn),
        ("{ fetch().await; use crate::fetch; }", Severity::Warn),
        ("{ use crate::r#fetch; fetch().await; }", Severity::Warn),
        ("{ use crate::*; fetch().await; }", Severity::Warn),
    ] {
        let source = format!(
            "{HANDLER}{ROUTER} async fn worker() {{ async fn fetch() {{}} fetch().await; {usage} }}"
        );
        assert_eq!(scan(&source, "")?.severity, expected, "{usage}");
    }
    let qualified = ROUTER
        .replace("Router::new()", "use axum::routing::*; Router::new()")
        .replace("get(fetch)", "get(crate::fetch)");
    assert_eq!(
        scan(&format!("{HANDLER}{qualified}"), "")?.severity,
        Severity::Info
    );
    Ok(())
}

#[test]
fn a_worker_can_import_the_handler_over_a_module_function() -> TestResult {
    for usage in [
        "use crate::*; fetch().await;",
        "use crate::*; spawn(fetch);",
        "use crate::*; async fn inner() { fetch().await; } inner().await;",
        "use crate::r#fetch; fetch().await;",
    ] {
        let source = format!(
            "{HANDLER}{ROUTER} mod jobs {{ async fn fetch() {{}} async fn worker() {{ {usage} }} }}"
        );
        assert_eq!(scan(&source, "")?.severity, Severity::Warn, "{usage}");
    }
    Ok(())
}

#[test]
fn ambiguous_calls_cannot_prove_timeout_coverage() -> TestResult {
    for (items, setup, layer) in [
        (
            "struct TimeoutLayer; impl TimeoutLayer { fn new(d: Duration) -> Self { log(d); TimeoutLayer } }",
            "use std::time::*;",
            "TimeoutLayer::new(LIMIT)",
        ),
        (
            "fn option_layer(t: T) -> Noop { drop(t); Noop }",
            "use std::time::*;",
            "option_layer(TimeoutLayer::new(LIMIT))",
        ),
        (
            "fn get(h: H) -> MethodRouter { spawn(h); axum::routing::get(ok) }",
            "use std::time::*;",
            "TimeoutLayer::new(LIMIT)",
        ),
        ("", "let get = |h| custom(h);", "TimeoutLayer::new(LIMIT)"),
        ("", "let r#get = |h| custom(h);", "TimeoutLayer::new(LIMIT)"),
    ] {
        let router = ROUTER
            .replace("get(fetch)", "get(crate::fetch)")
            .replace("Router::new()", &format!("{setup} Router::new()"))
            .replace("TimeoutLayer::new(LIMIT)", layer);
        let source = format!("{HANDLER}{items}{router}");
        assert_eq!(scan(&source, "")?.severity, Severity::Warn, "{source}");
    }
    Ok(())
}

#[test]
fn a_worker_can_reexport_the_handler_in_a_local_module() -> TestResult {
    let source = format!(
        "{HANDLER}{ROUTER} mod jobs {{ pub async fn fetch() {{}} }}
        async fn worker() {{ mod jobs {{ pub use crate::fetch; }} jobs::fetch().await; }}"
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Warn);
    Ok(())
}

#[test]
fn direct_calls_to_local_router_functions_forward_the_layer() -> TestResult {
    let source = format!(
        r#"{HANDLER}
        pub async fn main() {{
            async fn run(t: Option<TimeoutLayer>) {{
                let app = Router::new().route("/", get(fetch)).layer(option_layer(t));
                axum::serve(l, app).await;
            }}
            run(Some(TimeoutLayer::new(LIMIT))).await;
        }}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Info);
    let mixed = source.replace("run(Some", "run(None).await; run(Some");
    assert_eq!(scan(&mixed, "")?.severity, Severity::Warn);
    Ok(())
}

#[test]
fn forwarded_timeouts_count_only_from_actual_callers() -> TestResult {
    let source = format!(
        r#"{HANDLER}
        fn method() -> MethodRouter {{ get(fetch) }}
        async fn run(t: Option<TimeoutLayer>) {{
            let app = Router::new().route("/", get(method())).layer(option_layer(t));
            axum::serve(l, app).await;
        }}
        async fn forward(t: Option<TimeoutLayer>) {{ run(t).await; }}
        pub async fn main() {{ forward(Some(TimeoutLayer::new(LIMIT))).await; }}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Info);
    for call in ["run(None)", "forward(None)"] {
        let mixed = format!("{source} async fn other() {{ {call}.await; }}");
        assert_eq!(scan(&mixed, "")?.severity, Severity::Warn, "{call}");
    }
    Ok(())
}

#[test]
fn the_same_registration_can_reach_multiple_servers() -> TestResult {
    for (source, other) in [
        (
            r#"impl App {
            fn raw(&self) -> Router { Router::new().route("/", get(fetch)) }
            pub fn public(&self) -> Router { self.raw().layer(TimeoutLayer::new(LIMIT)) }
        }"#,
            "async fn internal(app: App) { axum::serve(l, app.raw()).await; }",
        ),
        (
            r#"async fn run(t: Option<TimeoutLayer>) {
            let app = Router::new().route("/", get(fetch)).layer(option_layer(t));
            axum::serve(l, app).await;
        }
        async fn public() { run(Some(TimeoutLayer::new(LIMIT))).await; }"#,
            "async fn internal() { run(None).await; }",
        ),
    ] {
        let covered = format!("{HANDLER}{source}");
        assert_eq!(scan(&covered, "")?.severity, Severity::Info, "{source}");
        assert_eq!(
            scan(&format!("{covered}{other}"), "")?.severity,
            Severity::Warn,
            "{other}"
        );
    }
    let source = format!(
        r#"{HANDLER}
        fn run() {{
            let r = Router::new().route("/", get(fetch));
            start(r.clone().layer(TimeoutLayer::new(LIMIT)), r);
        }}"#
    );
    assert_eq!(scan(&source, "")?.severity, Severity::Warn);
    Ok(())
}

#[test]
fn all_mounts_count_across_packages() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = ['api', 'server']\nresolver = '2'\n",
    )?;
    fs::write(
        root.join("axum-doctor.toml"),
        "[rules]\nAXD6002.enabled = true\n",
    )?;
    for (name, deps) in [("api", ""), ("server", "api = { path = '../api' }")] {
        fs::create_dir_all(root.join(name).join("src"))?;
        fs::write(
            root.join(name).join("Cargo.toml"),
            format!(
            "[package]\nname = '{name}'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n{deps}\n"
        ),
        )?;
    }
    fs::write(
        root.join("api/src/lib.rs"),
        format!(
            r#"{HANDLER}
        pub fn raw() -> Router {{ Router::new().route("/", get(fetch)) }}"#
        ),
    )?;
    for mount in [".merge(api::raw())", ".nest(\"/api\", api::raw())"] {
        let covered = format!(
            "pub fn app() -> Router {{ Router::new(){mount}.layer(TimeoutLayer::new(LIMIT)) }}"
        );
        let other = format!("pub fn other() -> Router {{ Router::new(){mount} }}");
        for (extra, expected) in [("", Severity::Info), (other.as_str(), Severity::Warn)] {
            fs::write(root.join("server/src/lib.rs"), format!("{covered}{extra}"))?;
            lock_dependencies(root.as_std_path())?;
            let report = run_check(&ScanOptions {
                manifest_path: Some(root.join("Cargo.toml")),
                workspace: true,
                ..ScanOptions::default()
            })?;
            let clients = report
                .diagnostics
                .iter()
                .filter(|d| d.id == "AXD6002")
                .map(|d| d.severity)
                .collect::<Vec<_>>();
            assert_eq!(clients, [expected], "{mount} {extra}");
        }
    }
    Ok(())
}

#[test]
fn inspect_the_oauth_adapter_before_trusting_an_awaited_borrow() -> TestResult {
    let source = r#"
        struct Http(reqwest::Client);
        impl<'c> oauth2::AsyncHttpClient<'c> for Http {
            fn call(&'c self, req: Request) -> Self::Future {
                Box::pin(async move {
                    let response = self.0.execute(req).await?;
                    let status = response.status();
                    build_response(status, response.bytes().await?)
                })
            }
        }
        async fn exchange() {
            let client = Http(reqwest::Client::builder().build()?);
            let token = oauth.exchange_code(code).request_async(&client).await?;
        }
        fn app() -> Router {
            OpenApiRouter::new().routes(routes!(exchange)).layer(TimeoutLayer::new(LIMIT))
        }
    "#;
    assert_eq!(scan(source, "")?.severity, Severity::Info);
    let imported = source
        .replace(
            "struct Http(reqwest::Client);",
            "use reqwest::Client; use oauth2::AsyncHttpClient; struct Http(Client);",
        )
        .replace(
            "impl<'c> oauth2::AsyncHttpClient",
            "impl<'c> AsyncHttpClient",
        );
    assert_eq!(scan(&imported, "")?.severity, Severity::Info);
    for changed in [
        source.replace("struct Http", "#[derive(Clone)] struct Http"),
        source.replace("self.0.execute(req)", "spawn(self.0.clone().execute(req))"),
        source.replace("response.bytes().await?", "response"),
        source.replace("request_async", "unresolved"),
        format!("{source} impl Http {{ fn leak(&self) -> Client {{ self.0.clone() }} }}"),
        format!("{source} mod nested {{ impl Drop for super::Http {{ fn drop(&mut self) {{ spawn(self.0.clone()); }} }} }}"),
        format!("{source} fn hidden() {{ impl Drop for Http {{ fn drop(&mut self) {{ spawn(self.0.clone()); }} }} }}"),
        format!("{source} fn hidden() {{ type Adapter = Http; impl Drop for Adapter {{ fn drop(&mut self) {{ spawn(self.0.clone()); }} }} }}"),
        format!("{source} impl Drop for (Http) {{ fn drop(&mut self) {{ spawn(self.0.clone()); }} }}"),
        format!("{source} register_adapter!(Http);"),
    ] {
        assert_eq!(scan(&changed, "")?.severity, Severity::Warn, "{changed}");
    }
    Ok(())
}
