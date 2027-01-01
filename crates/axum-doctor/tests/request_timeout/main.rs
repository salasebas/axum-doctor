mod branch_joins;
#[path = "../support/lockfile.rs"]
mod lockfile;
mod modules_and_packages;
#[path = "../support/mod.rs"]
mod support;
mod waits;

use std::fs;
use std::path::Path;

use axum_doctor::{run_check, Diagnostic, Profile, ScanOptions, Severity};
use camino::Utf8PathBuf;
use lockfile::lock_dependencies;

const IMPORTS: &str = "
use std::time::Duration;
use axum::{middleware::{from_fn, Next}, routing::{get, post, MethodRouter}, Router};
use tower::{Layer, ServiceBuilder};
use tower_http::timeout::{RequestBodyTimeoutLayer, TimeoutLayer};
";

type Finding = (Severity, String, usize);

fn findings(files: &[(&str, &str)]) -> Result<Vec<Finding>, Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    write_package(temp.path(), "service", "", files)?;
    scan(temp.path())
}

fn write_package(
    root: &Path,
    name: &str,
    manifest: &str,
    files: &[(&str, &str)],
) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n[dependencies]\naxum = \"0.8\"\n{manifest}"),
    )?;
    for (path, source) in files {
        fs::write(root.join(path), source)?;
    }
    Ok(())
}

fn scan(root: &Path) -> Result<Vec<Finding>, Box<dyn std::error::Error>> {
    diagnostics(root)?
        .into_iter()
        .map(|diagnostic| {
            let span = diagnostic.span.ok_or("AXD3003 has no location")?;
            Ok((diagnostic.severity, span.file.to_string(), span.line))
        })
        .collect()
}

fn diagnostics(root: &Path) -> Result<Vec<Diagnostic>, Box<dyn std::error::Error>> {
    lock_dependencies(root)?;
    support::enable_rules(root, &["AXD3003"])?;
    let manifest = Utf8PathBuf::from_path_buf(root.join("Cargo.toml"))
        .map_err(|path| format!("path is not UTF-8: {}", path.display()))?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(manifest),
        workspace: true,
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    Ok(report
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.id == "AXD3003")
        .collect())
}

fn assert_severities(
    cases: &[(&str, impl AsRef<str>, &[Severity])],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    let mut root = String::new();
    for (index, (_, source, _)) in cases.iter().enumerate() {
        root.push_str(&format!("pub mod case_{index};\n"));
        files.push((
            format!("src/case_{index}.rs"),
            format!(
                "{IMPORTS}\n{}\nasync fn handler() {{ load().await }}",
                source.as_ref()
            ),
        ));
    }
    files.push(("src/lib.rs".to_owned(), root));
    let files = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect::<Vec<_>>();
    let findings = findings(&files)?;
    let mut failures = Vec::new();
    for (index, (name, _, expected)) in cases.iter().enumerate() {
        let file = format!("src/case_{index}.rs");
        let actual = findings
            .iter()
            .filter(|finding| finding.1 == file)
            .map(|finding| finding.0)
            .collect::<Vec<_>>();
        if actual != *expected {
            failures.push(format!("{name}: expected {expected:?}, found {actual:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

#[test]
fn inbound_timeouts_cover_the_service_they_wrap() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "service builder around the router",
            r#"async fn run(l: L) {
                let app = Router::new().route("/", get(handler));
                let app = ServiceBuilder::new().layer(TimeoutLayer::new(LIMIT)).service(app);
                axum::serve(l, app).await;
            }"#,
            &[],
        ),
        (
            "layer called on the router",
            r#"async fn run(l: L) {
                let app = Router::new().route("/", get(handler));
                axum::serve(l, TimeoutLayer::new(LIMIT).layer(app).into_make_service()).await;
            }"#,
            &[],
        ),
        (
            "method router and handler",
            r#"pub fn app() -> Router {
                Router::new()
                    .route("/a", get(handler).layer(TimeoutLayer::new(LIMIT)))
                    .route("/b", get(handler.layer(TimeoutLayer::new(LIMIT))))
            }"#,
            &[],
        ),
        (
            "stack held in variables",
            r#"pub fn app() -> Router {
                let timeout = TimeoutLayer::new(LIMIT);
                let stack = ServiceBuilder::new().layer(tower::layer::util::Identity::new()).layer(timeout);
                Router::new().route("/", get(handler)).layer(stack)
            }"#,
            &[],
        ),
        (
            "optional layer",
            r#"pub fn app(limit: Option<Duration>) -> Router {
                Router::new().route("/", get(handler)).layer(
                    ServiceBuilder::new().option_layer(limit.map(|limit| TimeoutLayer::new(limit))),
                )
            }"#,
            &[],
        ),
        (
            "conditional reassignment",
            r#"pub fn app(limit: Option<Duration>) -> Router {
                let mut app = Router::new().route("/", get(handler));
                if let Some(limit) = limit { app = app.layer(TimeoutLayer::new(limit)); }
                app
            }"#,
            &[],
        ),
        (
            "early exit before the layer",
            r#"async fn run(l: L, ok: bool) -> anyhow::Result<()> {
                let app = Router::new().route("/", get(handler));
                if !ok { anyhow::bail!("stop"); }
                axum::serve(l, app.layer(TimeoutLayer::new(LIMIT))).await?;
                Ok(())
            }"#,
            &[],
        ),
        (
            "method called on self",
            r#"impl Server {
                fn router(&self) -> Router { Router::new().route("/", get(handler)) }
                async fn run(self, l: L) {
                    let app = self.router().layer(TimeoutLayer::new(LIMIT));
                    tokio::spawn(async move { axum::serve(l, app).await });
                }
            }"#,
            &[],
        ),
        (
            "custom middleware with a deadline",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                match tokio::time::timeout(LIMIT, next.run(request)).await {
                    Ok(response) => response,
                    Err(_) => timed_out(),
                }
            }"#,
            &[],
        ),
        (
            "every match arm and an early return",
            r#"pub fn app(mode: Mode) -> Router {
                let app = Router::new().route("/", get(handler));
                if mode.is_fast() { return app.layer(TimeoutLayer::new(FAST)); }
                match mode {
                    Mode::Slow => app.layer(TimeoutLayer::new(SLOW)),
                    Mode::Other => { let app = app.layer(TimeoutLayer::new(LIMIT)); app }
                }
            }"#,
            &[],
        ),
        (
            "let else, break and return drop the router before it is served",
            r#"async fn run(l: L, limits: Limits) {
                loop {
                    let app = Router::new().route("/", get(handler));
                    let Some(limit) = limits.next() else { return };
                    if limit.is_zero() { break; }
                    axum::serve(l, app.layer(TimeoutLayer::new(limit))).await;
                }
            }"#,
            &[],
        ),
        (
            "associated functions",
            r#"impl Api {
                fn routes() -> Router { Router::new().route("/", get(handler)) }
                pub fn app() -> Router { Self::routes().layer(TimeoutLayer::new(LIMIT)) }
            }
            async fn run(l: L) { axum::serve(l, Api::app()).await; }"#,
            &[],
        ),
        (
            "closure middleware with a deadline",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler)).layer(from_fn(|request, next: Next| async move {
                    tokio::time::timeout(LIMIT, next.run(request)).await.unwrap_or_else(|_| timed_out())
                }))
            }"#,
            &[],
        ),
        (
            "deadline behind an alias",
            r#"use tokio::time::timeout as deadline;
            pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                deadline(LIMIT, async { next.run(request).await }).await.unwrap_or_else(|_| timed_out())
            }"#,
            &[],
        ),
        (
            "layer replaced by a fake in tests",
            r#"#[cfg(test)] use fakes::NoLayer as Deadline;
            #[cfg(not(test))] use tower_http::timeout::TimeoutLayer as Deadline;
            pub fn app() -> Router { Router::new().route("/", get(handler)).layer(Deadline::new(LIMIT)) }"#,
            &[],
        ),
        (
            "layer behind a type alias",
            r#"type Deadline = tower_http::timeout::TimeoutLayer;
            pub fn app() -> Router { Router::new().route("/", get(handler)).layer(Deadline::new(LIMIT)) }"#,
            &[],
        ),
        (
            "empty method router",
            r#"pub fn app() -> Router {
                Router::new().route("/", MethodRouter::new().get(handler.layer(TimeoutLayer::new(LIMIT))))
            }"#,
            &[],
        ),
        (
            "optional layer functions",
            r#"pub fn app(enabled: bool) -> Router {
                Router::new()
                    .route("/", get(handler))
                    .layer(tower::util::option_layer(enabled.then_some(TimeoutLayer::new(LIMIT))))
            }"#,
            &[],
        ),
        (
            "tower timeout service around the router",
            r#"async fn run(l: L) {
                let app = Router::new().route("/", get(handler));
                axum::serve(l, tower::timeout::Timeout::new(app, LIMIT)).await;
            }"#,
            &[],
        ),
        (
            "server builder and typed routes",
            r#"async fn run(address: Address) {
                let app = Router::new().typed_get(handler).layer(TimeoutLayer::new(LIMIT));
                axum_server::bind(address).serve(app.into_make_service()).await;
            }"#,
            &[],
        ),
        (
            "test-only early return",
            r#"pub fn app(mode: Mode) -> Router {
                #[cfg(test)]
                { return Router::new().route("/testing", get(handler)); }
                match mode {
                    #[cfg(test)]
                    Mode::Test => Router::new().route("/testing", get(handler)),
                    Mode::Live => Router::new().route("/", get(handler)).layer(TimeoutLayer::new(LIMIT)),
                }
            }"#,
            &[],
        ),
        (
            "same alias in another module",
            r#"mod other { type TimeoutLayer = tower_http::timeout::RequestBodyTimeoutLayer; }
            pub fn app() -> Router {
                Router::new().route("/", get(handler)).layer(tower_http::timeout::TimeoutLayer::new(LIMIT))
            }"#,
            &[],
        ),
        (
            "test router nested in a test-only block",
            r#"pub fn app() -> Router {
                #[cfg(test)]
                { fn fixture() -> Router { Router::new().route("/test", get(handler)) } }
                Router::new().route("/", get(handler)).layer(TimeoutLayer::new(LIMIT))
            }"#,
            &[],
        ),
        (
            "methods added conditionally before the layer",
            r#"pub fn app(writable: bool) -> Router {
                let mut methods = MethodRouter::new().get(handler);
                if writable { methods = methods.post(handler); }
                Router::new().route("/", methods.layer(TimeoutLayer::new(LIMIT)))
            }"#,
            &[],
        ),
        (
            "names imported inside the function",
            r#"pub fn app() -> Router {
                use tower::ServiceBuilder as Stack;
                use tower_http::timeout::TimeoutLayer as Deadline;
                Router::new()
                    .merge(Router::new().route("/a", get(handler)).layer(Deadline::new(LIMIT)))
                    .merge(Router::new().route("/b", get(handler)).layer(Stack::new().timeout(LIMIT)))
            }"#,
            &[],
        ),
        (
            "deadline inside an async block",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                use tokio::time::timeout;
                timeout(LIMIT, async { annotate(next.run(request).await) }).await.unwrap_or_else(|_| timed_out())
            }"#,
            &[],
        ),
        (
            "same name imported again in an inner block",
            r#"pub fn app() -> Router {
                let layer = {
                    use tower_http::timeout::RequestBodyTimeoutLayer as Limit;
                    Limit::new(LIMIT)
                };
                use tower_http::timeout::TimeoutLayer as Limit;
                Router::new().route("/", get(handler)).layer(layer).layer(Limit::new(LIMIT))
            }"#,
            &[],
        ),
        (
            "function imported inside a block next to one with a timeout",
            r#"fn protect(app: Router) -> Router { app.layer(TimeoutLayer::new(LIMIT)) }
            mod admin {
                use super::*;
                pub fn protect(app: Router) -> Router { app }
            }
            pub fn app() -> Router {
                let private = {
                    use self::admin::protect;
                    protect(Router::new().route("/admin", get(handler)).layer(TimeoutLayer::new(LIMIT)))
                };
                protect(Router::new().route("/", get(handler))).merge(private)
            }"#,
            &[],
        ),
        (
            "test-only match arm without the layer",
            r#"pub fn app(mode: Mode) -> Router {
                match mode {
                    #[cfg(test)]
                    Mode::Test => Router::new().route("/testing", get(handler)),
                    Mode::Live => Router::new().route("/", get(handler)).layer(TimeoutLayer::new(LIMIT)),
                }
            }"#,
            &[],
        ),
        (
            "factory whose last production expression precedes test-only code",
            r#"pub fn app() -> Router { routes().layer(TimeoutLayer::new(LIMIT)) }
            fn routes() -> Router {
                { Router::new().route("/", get(handler)) }
                #[cfg(test)]
                { fixture() }
            }"#,
            &[],
        ),
        (
            "test-only local names that shadow production ones",
            r#"fn protect(app: Router) -> Router { app.layer(TimeoutLayer::new(LIMIT)) }
            pub fn app() -> Router {
                #[cfg(test)]
                use fakes::NoLayer as Deadline;
                #[cfg(not(test))]
                use tower_http::timeout::TimeoutLayer as Deadline;
                Router::new().route("/", get(handler)).layer(Deadline::new(LIMIT)).merge(admin())
            }
            fn admin() -> Router {
                #[cfg(test)]
                fn protect(app: Router) -> Router { app }
                protect(Router::new().route("/admin", get(handler)))
            }"#,
            &[],
        ),
        (
            "router used only by tests",
            r#"#[cfg(test)] mod tests { pub fn app() -> Router { Router::new().route("/", get(handler)) } }"#,
            &[],
        ),
        (
            "middleware that imports tokio::time through self",
            r#"use tokio::time::{self, Instant};
            pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                time::timeout(LIMIT, next.run(request)).await.unwrap_or_else(|_| timed_out())
            }"#,
            &[],
        ),
    ])
}

#[test]
fn services_outside_a_timeout_are_reported() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "a handler in another module shares the factory name",
            r#"mod pages { pub async fn index() { load().await } }
            pub fn pages() -> Router { Router::new().route("/", get(pages::index)) }
            pub fn index() -> Router { Router::new().route("/other", get(handler)) }"#,
            &[Severity::Warn, Severity::Warn],
        ),
        (
            "opaque stack returned by a local constructor",
            r#"struct Stack;
            impl Stack {
                fn new() -> Self { sdk::base().layer(TraceLayer::new_for_http()) }
            }
            pub fn app() -> Router { Router::new().route("/", get(handler)).layer(Stack::new()) }"#,
            &[Severity::Warn],
        ),
        (
            "body timeouts leave the handler unbounded",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler)).layer(RequestBodyTimeoutLayer::new(LIMIT))
            }"#,
            &[Severity::Warn],
        ),
        (
            "one method outside the layer",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler).layer(TimeoutLayer::new(LIMIT)).post(handler))
            }"#,
            &[Severity::Warn],
        ),
        (
            "unused timeout layer",
            r#"pub fn app() -> Router {
                let _timeout = TimeoutLayer::new(LIMIT);
                Router::new().route("/", get(handler))
            }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that only times a lookup",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(session)) }
            async fn session(request: Request, next: Next) -> Response {
                let _ = tokio::time::timeout(LIMIT, load_session()).await;
                next.run(request).await
            }"#,
            &[Severity::Warn],
        ),
        (
            "same factory served with and without a timeout",
            r#"fn routes() -> Router { Router::new().route("/", get(handler)) }
            async fn public(l: L) { axum::serve(l, routes().layer(TimeoutLayer::new(LIMIT))).await; }
            async fn internal(l: L) { axum::serve(l, routes()).await; }"#,
            &[Severity::Warn],
        ),
        (
            "listener without the timeout its sibling has",
            r#"async fn run(l: L, tls: bool) {
                let app = Router::new().route("/", get(handler));
                if tls { axum::serve(l, app.layer(TimeoutLayer::new(LIMIT))).await; }
                else { axum::serve(l, app).await; }
            }"#,
            &[Severity::Warn],
        ),
        (
            "timeouts on routers that shadow this one",
            r#"async fn run(l: L, mut others: Others) {
                let app = Router::new().route("/", get(handler));
                while let Some(app) = others.next() { launch(app.layer(TimeoutLayer::new(LIMIT))); }
                for app in others { launch(app.layer(TimeoutLayer::new(LIMIT))); }
                if ready() && let Some(app) = others.last() { launch(app.layer(TimeoutLayer::new(LIMIT))); }
                axum::serve(l, app).await;
            }"#,
            &[Severity::Warn],
        ),
        (
            "match arm that serves without the timeout",
            r#"async fn run(l: L, mode: Mode) {
                let app = Router::new().route("/", get(handler));
                match mode {
                    Mode::Public => axum::serve(l, app.layer(TimeoutLayer::new(LIMIT))).await,
                    Mode::Internal => axum::serve(l, app).await,
                }
            }"#,
            &[Severity::Warn],
        ),
        (
            "method router merged after the layer",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler).layer(TimeoutLayer::new(LIMIT)).merge(post(handler)))
            }"#,
            &[Severity::Warn],
        ),
        (
            "timeout applied only in tests",
            r#"pub fn app() -> Router {
                let mut app = Router::new().route("/", get(handler));
                #[cfg(test)]
                { app = app.layer(TimeoutLayer::new(LIMIT)); }
                app
            }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that only times the response body",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(buffer)) }
            async fn buffer(request: Request, next: Next) -> Response {
                let body = next.run(request).await.into_body();
                tokio::time::timeout(LIMIT, to_bytes(body)).await.into_response()
            }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that mentions a timeout in a log",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(log)) }
            async fn log(request: Request, next: Next) -> Response {
                tracing::info!("no timeout set");
                next.run(request).await
            }"#,
            &[Severity::Warn],
        ),
        (
            "router behind a type alias",
            r#"type App = Router<()>;
            pub fn app() -> App { App::new().route("/", get(handler)) }"#,
            &[Severity::Warn],
        ),
        (
            "server builder and typed routes",
            r#"async fn run(address: Address) {
                let app = Router::new().typed_get(handler);
                axum_server::bind(address).serve(app.into_make_service()).await;
            }"#,
            &[Severity::Warn],
        ),
        (
            "method registered conditionally on an empty method router",
            r#"pub fn app(enabled: bool) -> Router {
                let mut methods = MethodRouter::new();
                if enabled { methods = methods.get(handler); }
                Router::new().route("/", methods)
            }"#,
            &[Severity::Warn],
        ),
        (
            "method added conditionally after the layer",
            r#"pub fn app(writable: bool) -> Router {
                let mut methods = get(handler).layer(TimeoutLayer::new(LIMIT));
                if writable { methods = methods.post(handler); }
                Router::new().route("/", methods)
            }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that delegates to a deadline only in tests",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                #[cfg(test)]
                { return bounded(request, next).await; }
                next.run(request).await
            }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that delegates to a deadline only in a test match arm",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                match mode() {
                    #[cfg(test)]
                    Mode::Test => return bounded(request, next).await,
                    _ => {}
                }
                next.run(request).await
            }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that times the request only in tests",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                tokio::time::timeout(LIMIT, async {
                    #[cfg(test)]
                    next.run(request).await;
                    load_session().await
                }).await;
                next.run(request).await
            }"#,
            &[Severity::Warn],
        ),
        (
            "router name aliased in another module",
            r#"mod outbound { type Router = SomeOtherRouter; }
            pub fn app() -> axum::Router { axum::Router::new().route("/", get(handler)) }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that times the body of a finished response",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(buffer)) }
            async fn buffer(request: Request, next: Next) -> Response {
                tokio::time::timeout(LIMIT, to_bytes(next.run(request).await.into_body(), 1024)).await.into_response()
            }"#,
            &[Severity::Warn],
        ),
        (
            "router renamed inside the function",
            r#"pub fn app() -> Router {
                use axum::Router as App;
                App::new().route("/", get(handler))
            }"#,
            &[Severity::Warn],
        ),
        (
            "function imported inside a block next to one without a timeout",
            r#"fn protect(app: Router) -> Router { app }
            mod admin {
                use super::*;
                pub fn protect(app: Router) -> Router { app.layer(TimeoutLayer::new(LIMIT)) }
            }
            pub fn app() -> Router {
                let private = {
                    use self::admin::protect;
                    protect(Router::new().route("/admin", get(handler)).layer(TimeoutLayer::new(LIMIT)))
                };
                protect(Router::new().route("/", get(handler))).merge(private)
            }"#,
            &[Severity::Warn],
        ),
        (
            "two routers with different policies",
            r#"pub fn slow() -> Router { Router::new().route("/", get(handler)) }
            pub fn fast() -> Router { Router::new().route("/", get(handler)).layer(TimeoutLayer::new(LIMIT)) }"#,
            &[Severity::Warn],
        ),
    ])
}

#[test]
fn unresolved_chains_never_claim_a_missing_timeout() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "trace layer wraps an opaque service",
            r#"pub fn app() -> Router {
                use axum::routing::get_service;
                use tower_http::trace::TraceLayer;
                Router::new().route("/", get_service(TraceLayer::new_for_http().layer(sdk::service())))
            }"#,
            &[],
        ),
        (
            "identity helper with an extractor limit",
            r#"fn id<T>(value: T) -> T { value }
            pub fn app() -> Router {
                Router::new().route("/", get(handler)).layer(id(axum::extract::DefaultBodyLimit::max(1)))
            }"#,
            &[Severity::Info],
        ),
        (
            "layer from another crate",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(sdk::stack()) }"#,
            &[Severity::Info],
        ),
        (
            "timeout layer from another crate",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(sdk::TimeoutLayer::new()) }"#,
            &[Severity::Info],
        ),
        (
            "router handed to unknown code",
            r#"async fn run() { sdk::launch(Router::new().route("/", get(handler))).await; }"#,
            &[Severity::Info],
        ),
        (
            "router stored in a struct",
            r#"fn server() -> Server { Server { app: Router::new().route("/", get(handler)) } }"#,
            &[Severity::Info],
        ),
        (
            "factory reached through an unresolved method",
            r#"impl Api { fn build_api(&self) -> Router { Router::new().route("/", get(handler)) } }
            async fn run(l: L, api: Api) { axum::serve(l, api.build_api().layer(TimeoutLayer::new(LIMIT))).await; }"#,
            &[Severity::Info],
        ),
        (
            "unparsed macro",
            r#"async fn run(l: L) {
                let app = Router::new().route("/", get(handler));
                tokio::select! { result = axum::serve(l, app) => result, _ = stop() => Ok(()) };
            }"#,
            &[Severity::Info],
        ),
        (
            "handler built by another crate",
            r#"pub fn app() -> Router { Router::new().route("/", get(sdk::handler())) }"#,
            &[],
        ),
        (
            "service from another crate inside a builder",
            r#"pub fn app() -> Router {
                let service = ServiceBuilder::new().layer(TraceLayer::new()).service(sdk::service());
                Router::new().route_service("/", service)
            }"#,
            &[],
        ),
        (
            "router changed through a mutable borrow",
            r#"pub fn app() -> Router {
                let mut app = Router::new().route("/", get(handler));
                sdk::configure(&mut app);
                app
            }"#,
            &[Severity::Info],
        ),
        (
            "router built by a closure",
            r#"pub fn app() -> Router {
                let build = || Router::new().route("/", get(handler));
                build().layer(TimeoutLayer::new(LIMIT))
            }"#,
            &[Severity::Info],
        ),
        (
            "middleware that hands the request to another crate",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response { sdk::bounded(next.run(request)).await }"#,
            &[Severity::Info],
        ),
        (
            "middleware that races the request in a macro",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                tokio::select! {
                    response = next.run(request) => response,
                    _ = tokio::time::sleep(LIMIT) => timed_out(),
                }
            }"#,
            &[Severity::Info],
        ),
        (
            "recursive builder",
            r#"pub fn app() -> Router { build(3, Router::new().route("/", get(handler))) }
            fn build(left: u8, app: Router) -> Router { if left == 0 { app } else { build(left - 1, app) } }"#,
            &[Severity::Info],
        ),
        (
            "router mounted as a fallback",
            r#"pub fn app() -> Router {
                let pages = Router::new().route("/page", get(handler));
                Router::new()
                    .route("/api", get(handler))
                    .fallback_service(pages)
                    .route_layer(TimeoutLayer::new(LIMIT))
            }"#,
            &[Severity::Info],
        ),
        (
            "trait default that an implementor can replace",
            r#"pub trait Api { fn app(&self) -> Router { Router::new().route("/", get(handler)) } }"#,
            &[Severity::Info],
        ),
        (
            "trait default called through its implementor",
            r#"trait Factory { fn routes() -> Router { Router::new().route("/", get(handler)) } }
            impl Factory for Api {}
            pub fn app() -> Router { Api::routes().layer(TimeoutLayer::new(LIMIT)) }"#,
            &[Severity::Info],
        ),
        (
            "middleware that delegates to a helper",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response { bounded(request, next).await }
            async fn bounded(request: Request, next: Next) -> Response {
                tokio::time::timeout(LIMIT, next.run(request)).await.unwrap_or_else(|_| timed_out())
            }"#,
            &[Severity::Info],
        ),
        (
            "function nested in the factory",
            r#"pub fn app() -> Router {
                fn protect(app: Router) -> Router { app.layer(TimeoutLayer::new(LIMIT)) }
                protect(Router::new().route("/", get(handler)))
            }"#,
            &[Severity::Info],
        ),
        (
            "nested function that shadows one without a timeout",
            r#"fn protect(app: Router) -> Router { app }
            pub fn app() -> Router {
                fn protect(app: Router) -> Router { app.layer(TimeoutLayer::new(LIMIT)) }
                protect(Router::new().route("/", get(handler)))
            }"#,
            &[Severity::Info],
        ),
        (
            "nested function that shadows one with a timeout",
            r#"fn protect(app: Router) -> Router { app.layer(TimeoutLayer::new(LIMIT)) }
            pub fn app() -> Router {
                fn protect(app: Router) -> Router { app }
                protect(Router::new().route("/", get(handler)))
            }"#,
            &[Severity::Info],
        ),
        (
            "middleware that calls a project function named timeout",
            r#"mod wrappers { pub async fn timeout<F: Future>(_: Duration, future: F) -> F::Output { future.await } }
            pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                wrappers::timeout(LIMIT, next.run(request)).await
            }"#,
            &[Severity::Info],
        ),
        (
            "middleware that uses next only to compute a duration",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                let _ = tokio::time::timeout(duration_for(&next), warm_up()).await;
                next.run(request).await
            }"#,
            &[Severity::Info],
        ),
        (
            "covered after an unresolved layer",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler)).layer(sdk::stack()).layer(TimeoutLayer::new(LIMIT))
            }"#,
            &[],
        ),
    ])
}

#[test]
fn an_unresolved_finding_names_the_code_it_could_not_follow(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let source = r#"pub fn app() -> Router {
        Router::new().route("/a", get(handler)).layer(sdk::stack())
            .route("/b", get(handler).layer(sdk::other()))
    }
    async fn handler() { load().await }
    "#;
    write_package(temp.path(), "service", "", &[("src/lib.rs", source)])?;
    let diagnostics = diagnostics(temp.path())?;
    let evidence = diagnostics
        .iter()
        .flat_map(|diagnostic| &diagnostic.evidence)
        .map(|evidence| (evidence.kind.as_str(), evidence.value.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        evidence,
        [
            ("routes", "/a (src/lib.rs:2), /b (src/lib.rs:3)"),
            ("unresolved", "`sdk::other(..)`, `sdk::stack(..)`"),
        ]
    );
    Ok(())
}

#[test]
fn a_builder_that_fans_out_past_the_call_limit_stays_unresolved(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut source = r#"pub fn app() -> Router { step_0(Router::new().route("/", get(handler))) }
async fn handler() { load().await }
fn step_14(app: Router) -> Router { app.layer(TimeoutLayer::new(LIMIT)) }
"#
    .to_owned();
    for step in 0..14 {
        let next = step + 1;
        source.push_str(&format!(
            "fn step_{step}(app: Router) -> Router {{ step_{next}(app.clone()).merge(step_{next}(app)) }}\n"
        ));
    }
    let findings = findings(&[("src/lib.rs", &source)])?;
    assert_eq!(findings, [(Severity::Info, "src/lib.rs".to_owned(), 1)]);
    Ok(())
}

#[test]
fn nested_timeouts_around_other_work_are_scanned_once() -> Result<(), Box<dyn std::error::Error>> {
    let nested = (0..40).fold("load_session()".to_owned(), |inner, _| {
        format!("tokio::time::timeout(LIMIT, {inner})")
    });
    let source = format!(
        "pub fn app() -> Router {{ Router::new().route(\"/\", get(handler)).layer(from_fn(session)) }}
async fn handler() {{ load().await }}
async fn session(request: Request, next: Next) -> Response {{ {nested}.await; next.run(request).await }}"
    );
    let findings = findings(&[("src/lib.rs", &source)])?;
    assert_eq!(findings, [(Severity::Warn, "src/lib.rs".to_owned(), 1)]);
    Ok(())
}

#[test]
fn a_long_route_chain_fits_the_default_thread_stack() -> Result<(), Box<dyn std::error::Error>> {
    let routes = ".route(\"/\", get(handler))".repeat(1_500);
    for test_code in ["", "#[cfg(test)] log();"] {
        let source = format!("pub fn app() -> Router {{ {test_code} Router::new(){routes} }}\nasync fn handler() {{ load().await }}");
        let findings = findings(&[("src/lib.rs", &source)])?;
        assert_eq!(findings, [(Severity::Warn, "src/lib.rs".to_owned(), 1)]);
    }
    Ok(())
}

#[test]
fn an_inline_suppression_applies_to_one_service() -> Result<(), Box<dyn std::error::Error>> {
    let actual = findings(&[(
        "src/lib.rs",
        "// web-doctor: ignore AXD3003 reason=\"streams for hours\"
pub fn events() -> Router { Router::new().route(\"/events\", get(handler)) }

pub fn api() -> Router { Router::new().route(\"/items\", get(handler)) }
async fn handler() { load().await }
",
    )])?;
    assert_eq!(actual, [(Severity::Warn, "src/lib.rs".to_owned(), 4)]);
    Ok(())
}
