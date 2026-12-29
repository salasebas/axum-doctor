use std::fs;
use std::path::Path;

use axum_doctor::{run_check, Profile, ScanOptions, Severity};
use camino::Utf8PathBuf;

const IMPORTS: &str = "
use std::time::Duration;
use axum::{middleware::{from_fn, Next}, routing::get, Router};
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
    let manifest = Utf8PathBuf::from_path_buf(root.join("Cargo.toml"))
        .map_err(|path| format!("path is not UTF-8: {}", path.display()))?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(manifest),
        workspace: true,
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    report
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.id == "AXD3003")
        .map(|diagnostic| {
            let span = diagnostic.span.ok_or("AXD3003 has no location")?;
            Ok((diagnostic.severity, span.file.to_string(), span.line))
        })
        .collect()
}

fn assert_severities(
    cases: &[(&str, &str, &[Severity])],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    let mut root = String::new();
    for (index, (_, source, _)) in cases.iter().enumerate() {
        root.push_str(&format!("mod case_{index};\n"));
        files.push((
            format!("src/case_{index}.rs"),
            format!("{IMPORTS}\n{source}\nasync fn handler() {{}}"),
        ));
    }
    files.push(("src/lib.rs".to_owned(), root));
    let files = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect::<Vec<_>>();
    let findings = findings(&files)?;
    for (index, (name, _, expected)) in cases.iter().enumerate() {
        let file = format!("src/case_{index}.rs");
        let actual = findings
            .iter()
            .filter(|finding| finding.1 == file)
            .map(|finding| finding.0)
            .collect::<Vec<_>>();
        assert_eq!(actual, *expected, "{name}");
    }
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
            r#"fn app() -> Router {
                Router::new()
                    .route("/a", get(handler).layer(TimeoutLayer::new(LIMIT)))
                    .route("/b", get(handler.layer(TimeoutLayer::new(LIMIT))))
            }"#,
            &[],
        ),
        (
            "stack held in variables",
            r#"fn app() -> Router {
                let timeout = TimeoutLayer::new(LIMIT);
                let stack = ServiceBuilder::new().layer(tower::layer::util::Identity::new()).layer(timeout);
                Router::new().route("/", get(handler)).layer(stack)
            }"#,
            &[],
        ),
        (
            "optional layer",
            r#"fn app(limit: Option<Duration>) -> Router {
                Router::new().route("/", get(handler)).layer(
                    ServiceBuilder::new().option_layer(limit.map(|limit| TimeoutLayer::new(limit))),
                )
            }"#,
            &[],
        ),
        (
            "conditional reassignment",
            r#"fn app(limit: Option<Duration>) -> Router {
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
            r#"fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(limit)) }
            async fn limit(request: Request, next: Next) -> Response {
                let response = next.run(request);
                tokio::time::timeout(LIMIT, response).await.unwrap_or_else(|_| timed_out())
            }"#,
            &[],
        ),
        (
            "router used only by tests",
            r#"#[cfg(test)] mod tests { fn app() -> Router { Router::new().route("/", get(handler)) } }"#,
            &[],
        ),
    ])
}

#[test]
fn services_outside_a_timeout_are_reported() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "body timeouts leave the handler unbounded",
            r#"fn app() -> Router {
                Router::new().route("/", get(handler)).layer(RequestBodyTimeoutLayer::new(LIMIT))
            }"#,
            &[Severity::Warn],
        ),
        (
            "one method outside the layer",
            r#"fn app() -> Router {
                Router::new().route("/", get(handler).layer(TimeoutLayer::new(LIMIT)).post(handler))
            }"#,
            &[Severity::Warn],
        ),
        (
            "unused timeout layer",
            r#"fn app() -> Router {
                let _timeout = TimeoutLayer::new(LIMIT);
                Router::new().route("/", get(handler))
            }"#,
            &[Severity::Warn],
        ),
        (
            "middleware that only times a lookup",
            r#"fn app() -> Router { Router::new().route("/", get(handler)).layer(from_fn(session)) }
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
            "two routers with different policies",
            r#"fn slow() -> Router { Router::new().route("/", get(handler)) }
            fn fast() -> Router { Router::new().route("/", get(handler)).layer(TimeoutLayer::new(LIMIT)) }"#,
            &[Severity::Warn],
        ),
    ])
}

#[test]
fn unresolved_chains_never_claim_a_missing_timeout() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "layer from another crate",
            r#"fn app() -> Router { Router::new().route("/", get(handler)).layer(sdk::stack()) }"#,
            &[Severity::Info],
        ),
        (
            "timeout layer from another crate",
            r#"fn app() -> Router { Router::new().route("/", get(handler)).layer(sdk::TimeoutLayer::new()) }"#,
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
            "covered after an unresolved layer",
            r#"fn app() -> Router {
                Router::new().route("/", get(handler)).layer(sdk::stack()).layer(TimeoutLayer::new(LIMIT))
            }"#,
            &[],
        ),
    ])
}

#[test]
fn callers_in_other_targets_and_packages_cover_a_factory() -> Result<(), Box<dyn std::error::Error>>
{
    let router = "use axum::{routing::get, Router};
        pub fn router() -> Router { Router::new().route(\"/\", get(handler)) }
        async fn handler() {}";
    let main = "fn main() {
            let app = api::router().layer(tower_http::timeout::TimeoutLayer::new(LIMIT));
            serve(listener, app);
        }";

    let temp = tempfile::tempdir()?;
    write_package(
        temp.path(),
        "api",
        "",
        &[("src/lib.rs", router), ("src/main.rs", main)],
    )?;
    assert_eq!(scan(temp.path())?, []);

    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"api\", \"server\"]\nresolver = \"2\"\n",
    )?;
    write_package(
        &temp.path().join("api"),
        "api",
        "",
        &[("src/lib.rs", router)],
    )?;
    write_package(
        &temp.path().join("server"),
        "server",
        "api = { path = \"../api\" }\n",
        &[("src/main.rs", main)],
    )?;
    assert_eq!(scan(temp.path())?, []);
    Ok(())
}

#[test]
fn an_inline_suppression_applies_to_one_service() -> Result<(), Box<dyn std::error::Error>> {
    let actual = findings(&[(
        "src/lib.rs",
        "// web-doctor: ignore AXD3003 reason=\"streams for hours\"
fn events() -> Router { Router::new().route(\"/events\", get(handler)) }

fn api() -> Router { Router::new().route(\"/items\", get(handler)) }
",
    )])?;
    assert_eq!(actual, [(Severity::Warn, "src/lib.rs".to_owned(), 4)]);
    Ok(())
}
