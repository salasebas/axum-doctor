use axum_doctor::Severity;

use super::{assert_severities, diagnostics, findings, write_package};

#[test]
fn the_wait_and_missing_deadline_must_belong_to_the_same_method(
) -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "only the immediate method is outside the layer",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler).layer(TimeoutLayer::new(LIMIT)).post(|| async {}))
            }"#,
            &[],
        ),
        (
            "only the waiting method is outside the layer",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(|| async {}).layer(TimeoutLayer::new(LIMIT)).post(handler))
            }"#,
            &[Severity::Warn],
        ),
        (
            "a helper registers a different method router in each branch",
            r#"fn mount(methods: MethodRouter) -> Router { Router::new().route("/", methods) }
            pub fn app(enabled: bool) -> Router {
                if enabled { mount(get(handler)) } else { mount(get(|| async {})) }
            }"#,
            &[Severity::Warn],
        ),
        (
            "a dropped clone cannot make a covered service look uncovered",
            r#"async fn run(listener: L) {
                let app = Router::new().route("/", get(handler));
                let unused = app.clone();
                axum::serve(listener, app.layer(TimeoutLayer::new(LIMIT))).await;
            }"#,
            &[],
        ),
    ])
}

#[test]
fn only_work_on_the_request_path_counts() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "test code, unused futures and spawned work",
            r#"async fn ok() {
                #[cfg(test)] setup().await;
                async fn nested() { fetch().await; }
                let _future = nested();
                tokio::spawn(async { fetch().await });
            }
            pub fn app() -> Router { Router::new().route("/", get(ok)) }"#,
            &[],
        ),
        (
            "a parameter shadows a waiting function",
            r#"pub fn app(handler: H) -> Router { Router::new().route("/", get(handler)) }"#,
            &[],
        ),
        (
            "an unresolved handler with the same name",
            r#"pub fn app() -> Router { Router::new().route("/", get(sdk::handler)) }"#,
            &[],
        ),
        (
            "a private factory is served",
            r#"fn app() -> Router { Router::new().route("/", get(|| async { lock.lock().await; })) }
            async fn run(listener: L) { axum::serve(listener, app()).await; }"#,
            &[Severity::Warn],
        ),
        (
            "a crate-private factory has no caller",
            r#"pub(crate) fn app() -> Router { Router::new().route("/", get(handler)) }"#,
            &[],
        ),
        (
            "a GET form reads the query",
            r#"async fn query(_: axum::Form<Query>) {}
            pub fn app() -> Router { Router::new().route("/", get(query)) }"#,
            &[],
        ),
        (
            "a POST form reads the body",
            r#"async fn submit(_: axum::Form<Data>) {}
            pub fn app() -> Router { Router::new().route("/", post(submit)) }"#,
            &[Severity::Warn],
        ),
    ])
}

#[test]
fn the_message_identifies_an_uncovered_wait() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let source = r#"
        use axum::Json as Payload;
        async fn update(_: Payload<Record>) {}
        pub fn app() -> Router {
            Router::new()
                .route("/health", get(|| async { "ok" }))
                .route("/opaque", get(external::handler))
                .route("/load", get(|| async { fetch().await }))
                .route("/save", post(update))
        }
    "#;
    write_package(temp.path(), "service", "", &[("src/lib.rs", source)])?;
    let report = diagnostics(temp.path())?;
    let [finding] = report.as_slice() else {
        return Err(format!("expected one service with a waiting handler, got {report:?}").into());
    };
    assert_eq!(finding.severity, Severity::Warn);
    assert!(finding.message.contains("/save"), "{}", finding.message);
    assert!(finding.message.contains("body"), "{}", finding.message);
    let routes = finding
        .evidence
        .iter()
        .find(|item| item.kind == "routes")
        .ok_or("missing routes")?;
    assert!(routes.value.starts_with("/save"));
    assert!(routes.value.contains("/load"));
    assert!(!routes.value.contains("/health"));
    assert!(!routes.value.contains("/opaque"));
    Ok(())
}

#[test]
fn an_imported_handler_can_wait() -> Result<(), Box<dyn std::error::Error>> {
    let actual = findings(&[
        (
            "src/lib.rs",
            r#"mod handlers;
pub fn app() -> Router {
    use handlers::load as fetch;
    Router::new().route("/items", get(fetch))
}"#,
        ),
        ("src/handlers.rs", "pub async fn load() { db().await; }"),
    ])?;
    assert_eq!(actual, [(Severity::Warn, "src/lib.rs".to_owned(), 4)]);
    Ok(())
}

#[test]
fn a_factory_in_a_private_module_needs_a_public_path_or_a_mount(
) -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"mod internal {
        pub fn app() -> Router { Router::new().route("/jobs", get(work)) }
        async fn work() { queue.next().await; }
    }"#;
    for (export, expected) in [
        ("", false),
        ("pub(crate) use internal::app;", false),
        ("pub use internal::app as routes;", true),
        ("pub use internal::*;", true),
    ] {
        let actual = findings(&[("src/lib.rs", &format!("{source}\n{export}"))])?;
        assert_eq!(actual.len(), usize::from(expected), "{export} {actual:?}");
    }
    Ok(())
}
