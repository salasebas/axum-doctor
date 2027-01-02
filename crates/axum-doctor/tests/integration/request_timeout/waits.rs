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
    assert!(finding
        .help
        .iter()
        .any(|help| help.contains("TimeoutLayer")));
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
fn unresolved_middleware_prompts_verification() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let source = r#"
        async fn handler() { load().await }
        pub fn app() -> Router {
            Router::new().route("/partners", get(handler)).layer(sdk::stack())
        }
    "#;
    write_package(temp.path(), "service", "", &[("src/lib.rs", source)])?;
    let report = diagnostics(temp.path())?;
    let [finding] = report.as_slice() else {
        return Err(format!("expected one unresolved timeout, got {report:?}").into());
    };
    assert_eq!(finding.severity, Severity::Info);
    assert!(finding.message.contains("/partners"));
    assert!(finding
        .help
        .iter()
        .any(|help| help.contains("Check whether")));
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

#[test]
fn coverage_and_waits_respect_unknown_receivers_and_local_bindings(
) -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "a trace layer says nothing about the stack underneath",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler)).layer(sdk::stack().layer(TraceLayer::new_for_http()))
            }"#,
            &[Severity::Info],
        ),
        (
            "a timeout covers even an unknown stack",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(handler)).layer(sdk::stack().layer(TimeoutLayer::new(LIMIT)))
            }"#,
            &[],
        ),
        (
            "an unresolved handler layer",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler.layer(sdk::stack()))) }"#,
            &[Severity::Info],
        ),
        (
            "a returned future uses a captured local",
            r#"pub fn app() -> Router {
                let handler = || async {};
                Router::new().route("/", get(move || handler()))
            }"#,
            &[],
        ),
        (
            "a returned future uses a closure local",
            r#"pub fn app() -> Router {
                Router::new().route("/", get(|| { let handler = || async {}; handler() }))
            }"#,
            &[],
        ),
    ])
}

#[test]
fn library_factories_need_an_exported_function_or_type() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "a public method on a private type",
            r#"struct Hidden;
            impl Hidden { pub fn router() -> Router { Router::new().route("/", get(handler)) } }"#,
            &[],
        ),
        (
            "a re-exported owner",
            r#"mod server {
                pub struct Server;
                impl Server { pub fn router(&self) -> Router { Router::new().route("/", get(super::handler)) } }
            }
            pub use server::Server as App;"#,
            &[Severity::Warn],
        ),
        (
            "a re-export through a glob",
            r#"mod server {
                mod users { pub fn app() -> Router { Router::new().route("/", get(crate_handler)) }
                    async fn crate_handler() { db().await; }
                }
                pub use users::app;
            }
            pub use server::*;"#,
            &[Severity::Warn],
        ),
        (
            "a re-exported module",
            r#"mod internal {
                pub mod api { pub fn app() -> Router { Router::new().route("/", get(super::super::handler)) } }
            }
            pub use internal::api;"#,
            &[Severity::Warn],
        ),
        (
            "a public trait implementation",
            r#"pub trait Api { fn router(&self) -> Router; }
            pub struct Server;
            impl Api for Server { fn router(&self) -> Router { Router::new().route("/", get(handler)) } }"#,
            &[Severity::Warn],
        ),
        (
            "discarding one instance does not hide a public factory",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)) }
            pub fn dump() { let _app = app(); }"#,
            &[Severity::Warn],
        ),
        (
            "a covered mount accounts for the factory",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)) }
            pub fn outer() -> Router { Router::new().nest("/api", app()).layer(TimeoutLayer::new(LIMIT)) }"#,
            &[],
        ),
    ])
}

#[test]
fn a_binary_module_is_not_an_export_of_the_library() -> Result<(), Box<dyn std::error::Error>> {
    let actual = findings(&[
        ("src/lib.rs", ""),
        ("src/main.rs", "pub mod admin; fn main() {}"),
        (
            "src/admin.rs",
            r#"pub fn app() -> Router { Router::new().route("/", get(|| async { db().await })) }"#,
        ),
    ])?;
    assert!(actual.is_empty(), "{actual:?}");
    Ok(())
}

#[test]
fn indirect_uses_keep_the_factory_in_the_callers_scope() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "factory inside select",
            r#"fn app() -> Router { Router::new().route("/", get(handler)) }
            async fn run() { tokio::select! { r = axum::serve(l, app()) => r, _ = stop() => Ok(()) } }"#,
            &[Severity::Info],
        ),
        (
            "factory passed by name",
            r#"fn app() -> Router { Router::new().route("/", get(handler)) }
            async fn run() { sdk::serve_with(app).await; }"#,
            &[Severity::Info],
        ),
        (
            "nested factory",
            r#"async fn run() {
                fn app() -> Router { Router::new().route("/", get(handler)) }
                axum::serve(l, app()).await;
            }"#,
            &[Severity::Info],
        ),
        (
            "an unrelated app in another module",
            r#"fn app() -> Router { Router::new().route("/", get(handler)) }"#,
            &[],
        ),
        (
            "a router moved into a vector",
            r#"async fn run() {
                let app = Router::new().route("/", get(handler));
                for router in vec![app] { axum::serve(l, router).await; }
            }"#,
            &[Severity::Info],
        ),
    ])
}

#[test]
fn routes_macro_checks_the_named_handlers() -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "only one handler waits",
            r#"async fn ready() {}
            pub fn app() -> OpenApiRouter {
                OpenApiRouter::new().routes(utoipa_axum::routes!(ready, handler))
            }"#,
            &[Severity::Warn],
        ),
        (
            "unknown and immediate handlers",
            r#"async fn ready() {}
            pub fn app() -> OpenApiRouter {
                OpenApiRouter::new().routes(routes!(external::fetch, ready))
            }"#,
            &[],
        ),
        (
            "a timeout around the router",
            r#"pub fn app() -> OpenApiRouter {
                OpenApiRouter::new().routes(routes!(handler)).layer(TimeoutLayer::new(LIMIT))
            }"#,
            &[],
        ),
    ])
}

#[test]
fn an_openapi_consumer_does_not_change_the_outer_factory_policy(
) -> Result<(), Box<dyn std::error::Error>> {
    assert_severities(&[
        (
            "only the outer factory covers the route",
            r#"pub fn users() -> Router { Router::new().route("/", get(handler)) }
            pub fn app() -> Router { Router::new().nest("/u", users()).layer(TimeoutLayer::new(LIMIT)) }
            pub fn spec() -> Api { let (_, api) = app().split_for_parts(); api }"#,
            &[],
        ),
        (
            "a nested factory contributes one warning",
            r#"pub fn app() -> Router { Router::new().nest("/u", users()) }
            pub fn users() -> Router { Router::new().route("/", get(handler)) }
            pub fn spec() -> Api { let (_, api) = app().split_for_parts(); api }"#,
            &[Severity::Warn],
        ),
        (
            "a dropped sibling can be exposed independently",
            r#"fn users() -> Router { Router::new().route("/", get(handler)) }
            pub fn covered() -> Router { users().layer(TimeoutLayer::new(LIMIT)) }
            pub fn exposed() -> Router { users() }
            pub fn dump() { let _ = exposed(); }"#,
            &[Severity::Warn],
        ),
    ])
}

#[test]
fn qualified_factory_calls_inside_select_are_uncertain() -> Result<(), Box<dyn std::error::Error>> {
    for (root, path) in [
        ("src/main.rs", "routes::app"),
        ("src/main.rs", "crate::routes::app"),
        ("src/lib.rs", "routes::app"),
    ] {
        let entry = format!(
            r#"pub mod routes;
            async fn main() {{
                tokio::select! {{
                    r = axum::serve(l, {path}().layer(TimeoutLayer::new(LIMIT))) => r,
                    _ = stop() => Ok(())
                }}
            }}"#
        );
        let routes =
            r#"pub fn app() -> Router { Router::new().route("/", get(|| async { db().await })) }"#;
        let actual = findings(&[(root, &entry), ("src/routes.rs", routes)])?;
        assert_eq!(
            actual,
            [(Severity::Info, "src/routes.rs".to_owned(), 1)],
            "{entry}"
        );
    }
    Ok(())
}

#[test]
fn imports_preserve_public_factories_and_uncertain_mounts() -> Result<(), Box<dyn std::error::Error>>
{
    assert_severities(&[
        (
            "owner imported from the parent",
            r#"pub struct Server;
            mod routes { use super::*;
                impl Server { pub fn router(&self) -> Router {
                    Router::new().route("/", get(super::handler))
                } }
            }"#,
            &[Severity::Warn],
        ),
        (
            "a local private owner takes precedence over the glob",
            r#"pub struct Server;
            mod routes { use super::*; struct Server;
                impl Server { pub fn router(&self) -> Router {
                    Router::new().route("/", get(super::handler))
                } }
            }"#,
            &[],
        ),
        (
            "a method called inside a macro",
            r#"struct Server;
            impl Server { fn build_service(&self) -> Router { Router::new().route("/", get(handler)) } }
            async fn run(s: Server) {
                tokio::select! { r = axum::serve(l, s.build_service()) => r, _ = stop() => Ok(()) }
            }"#,
            &[Severity::Info],
        ),
        (
            "a function export does not expose its namesake module",
            r#"mod router {
                pub fn router() -> Router { Router::new().route("/", get(super::handler)) }
                pub fn internal() -> Router { Router::new().route("/internal", get(super::handler)) }
            }
            pub use router::router;"#,
            &[Severity::Warn],
        ),
        (
            "public re-export through a private alias",
            r#"mod a { pub mod b { pub fn app() -> Router {
                Router::new().route("/", get(super::super::handler))
            } } }
            use a::b as c;
            pub use c::app;"#,
            &[Severity::Warn],
        ),
        (
            "ambiguous re-exports cannot prove a missing deadline",
            r#"pub mod a { pub fn app() -> Router { Router::new().route("/a", get(super::handler)) } }
            pub mod b { pub fn app() -> Router { Router::new().route("/b", get(super::handler)) } }
            mod all { #[cfg(x)] pub use super::a::app; #[cfg(not(x))] pub use super::b::app; }
            pub async fn run() { axum::serve(l, all::app().layer(TimeoutLayer::new(LIMIT))).await; }"#,
            &[Severity::Info, Severity::Info],
        ),
        (
            "an unrelated public factory retains its warning",
            r#"pub fn app() -> Router { Router::new().route("/", get(handler)) }
            async fn run() { sdk::app().await; }"#,
            &[Severity::Warn],
        ),
    ])
}

#[test]
fn select_keeps_generic_and_qualified_router_calls() -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"pub fn app<T>() -> Router { Router::new().route("/app", get(handler)) }
pub struct Server<T>(T);
impl<T> Server<T> {
    pub fn routes() -> Router { Router::new().route("/routes", get(handler)) }
    pub fn build<U>(&self) -> Router { Router::new().route("/build", get(handler)) }
    pub fn qualified() -> Router { Router::new().route("/qualified", get(handler)) }
}
async fn handler() { db().await; }
async fn main() {
    let s = Server(Pg);
    tokio::select! {
        _ = axum::serve(a, app::<Pg>().layer(TimeoutLayer::new(LIMIT))) => (),
        _ = axum::serve(b, Server::<Pg>::routes()) => (),
        _ = axum::serve(c, s.build::<Pg>()) => (),
        _ = axum::serve(d, <Server<Pg>>::qualified()) => (),
    }
}"#;
    for file in ["src/main.rs", "src/lib.rs"] {
        let mut actual = findings(&[(file, source)])?;
        actual.sort_by_key(|finding| finding.2);
        assert_eq!(
            actual,
            [1, 4, 5, 6].map(|line| (Severity::Info, file.to_owned(), line)),
            "{file}"
        );
    }
    Ok(())
}
