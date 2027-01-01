use std::fs;

use axum_doctor::Severity;

use super::{assert_severities, findings, scan, write_package};

#[test]
fn callers_in_other_targets_and_packages_cover_a_factory() -> Result<(), Box<dyn std::error::Error>>
{
    let router = "use axum::{routing::get, Router};
        pub fn router() -> Router { Router::new().route(\"/\", get(handler)) }
        async fn handler() { load().await }";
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
fn a_directory_without_a_module_does_not_hide_a_crate_of_its_name(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"api\", \"server\"]\nresolver = \"2\"\n",
    )?;
    let router = "use axum::{routing::get, Router};
        pub mod routes {
            pub fn router() -> Router { Router::new().route(\"/\", get(handler)) }
            async fn handler() { load().await }
        }
        pub use routes::*;";
    write_package(
        &temp.path().join("api"),
        "api",
        "",
        &[("src/lib.rs", router)],
    )?;
    let main = "#[path = \"api/config.rs\"] mod config;
        fn main() {
            let app = api::router().layer(tower_http::timeout::TimeoutLayer::new(config::limit()));
            serve(listener, app);
        }";
    fs::create_dir_all(temp.path().join("server/src/api"))?;
    write_package(
        &temp.path().join("server"),
        "server",
        "api = { path = \"../api\" }\n",
        &[
            ("src/main.rs", main),
            ("src/api/config.rs", "pub fn limit() -> Duration { LIMIT }"),
        ],
    )?;
    assert_eq!(scan(temp.path())?, []);
    Ok(())
}

const LAYERS: &str = "mod layers {
    pub async fn bounded(request: Request, next: Next) -> Response {
        tokio::time::timeout(LIMIT, next.run(request)).await.unwrap_or_else(|_| timed_out())
    }
    pub async fn logged(request: Request, next: Next) -> Response { next.run(request).await }
}
mod quiet { pub async fn bounded(request: Request, next: Next) -> Response { next.run(request).await } }";

#[test]
fn middleware_reached_through_a_module_reexport_is_inspected(
) -> Result<(), Box<dyn std::error::Error>> {
    let covered: &[Severity] = &[];
    let uncovered: &[Severity] = &[Severity::Warn];
    let unresolved: &[Severity] = &[Severity::Info];
    let reexports = [
        (
            "same-line middleware with the same name in another module",
            "mod fast { pub async fn limit(request: Request, next: Next) -> Response { \
                tokio::time::timeout(LIMIT, next.run(request)).await.unwrap_or_else(|_| timed_out()) \
            } } mod slow { pub async fn limit(request: Request, next: Next) -> Response { next.run(request).await } }",
            "fast::limit",
            covered,
        ),
        (
            "renamed module",
            "mod http { pub use super::layers as server; }",
            "http::server::bounded",
            covered,
        ),
        (
            "renamed module without a timeout",
            "mod http { pub use super::layers as server; }",
            "http::server::logged",
            uncovered,
        ),
        (
            "module named by self in a group",
            "mod http { pub use super::layers::{self}; }",
            "http::layers::bounded",
            covered,
        ),
        (
            "module renamed by self in a group",
            "mod http { pub use super::layers::{self as server}; }",
            "http::server::bounded",
            covered,
        ),
        (
            "module inside a re-exported module",
            "mod http { pub use super::api as v1; } mod api { pub use super::layers as server; }",
            "http::v1::server::bounded",
            covered,
        ),
        (
            "function renamed by its re-export",
            "mod http { pub use super::layers::bounded as limit; }",
            "http::limit",
            covered,
        ),
        (
            "glob",
            "mod http { pub use super::layers::*; }",
            "http::bounded",
            covered,
        ),
        (
            "module visible in the crate",
            "mod http { pub(crate) use super::quiet as server; }",
            "http::server::bounded",
            uncovered,
        ),
        (
            "another module in tests",
            "mod http {
                #[cfg(test)] pub use super::quiet as server;
                #[cfg(not(test))] pub use super::layers as server;
            }",
            "http::server::bounded",
            covered,
        ),
        (
            "two imports in one function next to a glob",
            "use quiet::*;
            pub fn local() -> Router {
                #[cfg(feature = \"a\")] use self::layers::bounded as limit;
                #[cfg(not(feature = \"a\"))] use self::quiet::bounded as limit;
                Router::new().route(\"/\", get(handler)).layer(from_fn(limit))
            }",
            "layers::bounded",
            unresolved,
        ),
        (
            "two targets in the project",
            "mod http {
                #[cfg(feature = \"a\")] pub use super::layers as server;
                #[cfg(not(feature = \"a\"))] pub use super::quiet as server;
            }",
            "http::server::bounded",
            unresolved,
        ),
        (
            "two targets and one outside the project",
            "mod http {
                #[cfg(feature = \"a\")] pub use super::layers as server;
                #[cfg(not(feature = \"a\"))] pub use sdk::layers as server;
            }",
            "http::server::bounded",
            unresolved,
        ),
        (
            "cycle",
            "mod http { pub use super::api::server; pub use super::api; }
            mod api { pub use super::http::server; pub use super::http; }",
            "http::server::bounded",
            unresolved,
        ),
        (
            "two targets imported by the module that uses them",
            "#[cfg(feature = \"a\")] pub use self::layers::{self as server};
            #[cfg(not(feature = \"a\"))] pub use self::quiet::{self as server};",
            "server::bounded",
            unresolved,
        ),
        (
            "two imported targets, one with a function of the same name",
            "pub fn layers() {}
            #[cfg(feature = \"a\")] pub use self::layers::{self as server};
            #[cfg(not(feature = \"a\"))] pub use self::quiet::{self as server};",
            "server::bounded",
            unresolved,
        ),
        (
            "module and function imported under one name",
            "pub use self::layers as server; pub use self::quiet::bounded as server;",
            "server::bounded",
            covered,
        ),
        (
            "function that shares its name with a module imported through self",
            "mod helpers { pub mod limit {} pub use super::layers::bounded as limit; }
            use helpers::limit::{self};
            async fn limit(request: Request, next: Next) -> Response { next.run(request).await }",
            "limit",
            uncovered,
        ),
    ];
    let cases = reexports.map(|(name, reexport, middleware, expected)| {
        let source = format!(
            "{LAYERS}\n{reexport}
            pub fn app() -> Router {{ Router::new().route(\"/\", get(handler)).layer(from_fn({middleware})) }}"
        );
        (name, source, expected)
    });
    assert_severities(&cases)
}

#[test]
fn an_absolute_path_to_a_dependency_ignores_a_local_reexport(
) -> Result<(), Box<dyn std::error::Error>> {
    let api = "pub mod mw {
        pub async fn limit(request: Request, next: Next) -> Response { next.run(request).await }
    }";
    let app = "async fn handler() { load().await }
    pub fn app() -> Router {
        Router::new().route(\"/\", get(handler)).layer(from_fn(::api::mw::limit))
    }";
    let in_module = format!(
        "{LAYERS}
        mod deadlines {{ pub use crate::layers::bounded as limit; }}
        pub mod app {{ mod api {{ pub use crate::deadlines as mw; }} {app} }}"
    );
    let in_root = format!(
        "{LAYERS}
        mod api {{ pub mod mw {{ pub(crate) use crate::layers::bounded as limit; }} }}
        {app}"
    );
    let imported = format!(
        "{LAYERS}
        pub mod api {{ pub mod mw {{ pub use crate::layers::bounded as limit; }} }}
        use ::api::mw::limit;
        async fn handler() {{ load().await }}
        pub fn app() -> Router {{ Router::new().route(\"/\", get(handler)).layer(from_fn(limit)) }}"
    );
    for server in [in_module, in_root, imported] {
        let temp = tempfile::tempdir()?;
        fs::write(
            temp.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"api\", \"server\"]\nresolver = \"2\"\n",
        )?;
        write_package(&temp.path().join("api"), "api", "", &[("src/lib.rs", api)])?;
        write_package(
            &temp.path().join("server"),
            "server",
            "api = { path = \"../api\" }\n",
            &[("src/lib.rs", &server)],
        )?;
        let severities = scan(temp.path())?
            .into_iter()
            .map(|finding| finding.0)
            .collect::<Vec<_>>();
        assert_eq!(severities, [Severity::Warn], "{server}");
    }
    Ok(())
}

#[test]
fn a_root_reexport_does_not_replace_a_local_module_or_an_external_crate(
) -> Result<(), Box<dyn std::error::Error>> {
    for (local_module, middleware, expected) in [
        (
            "mod api { pub use crate::layers::bounded; }",
            "api::bounded",
            None,
        ),
        (
            "mod service { pub mod api { pub use crate::layers::bounded; } }",
            "service::api::bounded",
            None,
        ),
        ("", "api::bounded", Some(Severity::Info)),
    ] {
        let source = format!(
            "{LAYERS}
            pub use quiet as api;
            pub mod server {{
                async fn handler() {{ load().await }}
                {local_module}
                pub fn app() -> Router {{ Router::new().route(\"/\", get(handler)).layer(from_fn({middleware})) }}
            }}"
        );
        let severities = findings(&[("src/lib.rs", &source)])?
            .into_iter()
            .map(|finding| finding.0)
            .collect::<Vec<_>>();
        assert_eq!(severities, Vec::from_iter(expected), "{local_module}");
    }
    Ok(())
}

#[test]
fn repeated_reexports_that_lengthen_a_path_are_followed_once(
) -> Result<(), Box<dyn std::error::Error>> {
    let reexports = "#[cfg(feature = \"a\")] pub use router::router;\n".repeat(8);
    let source = format!(
        "mod router {{ pub fn router() {{}} }}
        {reexports}
        pub fn app() -> Router {{ Router::new().route(\"/\", get(router::missing)) }}"
    );
    assert_severities(&[("growing path", source, &[])])
}

#[test]
fn middleware_reexported_by_another_package_is_inspected() -> Result<(), Box<dyn std::error::Error>>
{
    let middleware = "pub async fn bounded(request: Request, next: Next) -> Response {
            tokio::time::timeout(LIMIT, next.run(request)).await.unwrap_or_else(|_| timed_out())
        }
        pub async fn logged(request: Request, next: Next) -> Response { next.run(request).await }";
    let app = "use crate::server_middleware::{bounded, logged};
        pub fn covered() -> Router { Router::new().route(\"/\", get(handler)).layer(from_fn(bounded)) }
        pub fn uncovered() -> Router { Router::new().route(\"/\", get(handler)).layer(from_fn(logged)) }
        async fn handler() { load().await }";

    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"core\", \"server\"]\nresolver = \"2\"\n",
    )?;
    write_package(
        &temp.path().join("core"),
        "server-core",
        "",
        &[
            ("src/lib.rs", "pub mod middleware;"),
            ("src/middleware.rs", middleware),
        ],
    )?;
    write_package(
        &temp.path().join("server"),
        "server",
        "server-core = { path = \"../core\" }\n",
        &[
            (
                "src/lib.rs",
                "pub use server_core::middleware as server_middleware;\npub mod app;",
            ),
            ("src/app.rs", app),
        ],
    )?;
    let findings = scan(temp.path())?;
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!((findings[0].0, findings[0].2), (Severity::Warn, 3));
    Ok(())
}

#[test]
fn a_shared_router_uses_the_timeout_of_its_mount() -> Result<(), Box<dyn std::error::Error>> {
    let router = r#"pub fn router() -> Router { Router::new().route("/", get(handler)) }
        async fn handler() { load().await }"#;
    let main = "mod api; fn main() { serve(l, api::router().layer(TimeoutLayer::new(LIMIT))); }";
    assert_eq!(
        findings(&[
            ("src/lib.rs", "pub mod api;"),
            ("src/main.rs", main),
            ("src/api.rs", router),
        ])?,
        []
    );
    Ok(())
}

#[test]
fn a_shared_router_can_bind_to_different_handlers() -> Result<(), Box<dyn std::error::Error>> {
    let main = "mod api; mod handlers { pub async fn list() {} }
        fn main() { serve(l, api::router().layer(TimeoutLayer::new(LIMIT))); }";
    for handler in ["crate::handlers::list", "(crate::handlers::list)"] {
        let router =
            format!(r#"pub fn router() -> Router {{ Router::new().route("/", get({handler})) }}"#);
        assert_eq!(
            findings(&[
                (
                    "src/lib.rs",
                    "pub mod api; mod handlers { pub async fn list() { load().await; } }"
                ),
                ("src/main.rs", main),
                ("src/api.rs", &router),
            ])?,
            [(Severity::Warn, "src/api.rs".to_owned(), 1)]
        );
    }
    Ok(())
}

#[test]
fn an_excluded_library_root_keeps_scanned_modules_visible() -> Result<(), Box<dyn std::error::Error>>
{
    let router = r#"pub fn router() -> Router { Router::new().route("/", get(handler)) }
        async fn handler() { load().await }"#;
    assert_eq!(
        findings(&[
            (
                "axum-doctor.toml",
                "[paths]\nexclude = ['src/lib.rs']\n[rules]\nAXD3003.enabled = true"
            ),
            ("src/lib.rs", "pub mod api;"),
            (
                "src/main.rs",
                "fn main() { serve(l, service::api::router()); }"
            ),
            ("src/api.rs", router),
        ])?,
        [(Severity::Warn, "src/api.rs".to_owned(), 1)]
    );
    Ok(())
}

#[test]
fn an_alias_resolves_methods_in_the_defining_library() -> Result<(), Box<dyn std::error::Error>> {
    let lib = "pub struct Users; pub type Alias = crate::Users;
        impl Users { pub async fn list() { load().await; } }";
    let main = r#"struct Users; impl Users { async fn list() {} }
async fn main() { axum::serve(l, Router::new().route("/", get(service::Alias::list))).await; }"#;
    assert_eq!(
        findings(&[("src/lib.rs", lib), ("src/main.rs", main)])?,
        [(Severity::Warn, "src/main.rs".to_owned(), 2)]
    );
    Ok(())
}

#[test]
fn type_aliases_resolve_across_targets_and_packages() -> Result<(), Box<dyn std::error::Error>> {
    let aliases = "pub type Deadline = tower_http::timeout::TimeoutLayer;
        pub type AppRouter = axum::Router;";
    let main = "use api::{AppRouter, Deadline};
        fn bounded() -> AppRouter {
            axum::Router::new().route(\"/\", get(handler)).layer(Deadline::new(LIMIT))
        }
        fn unbounded() -> AppRouter { AppRouter::new().route(\"/\", get(handler)) }
        async fn handler() { load().await }
        fn main() { serve(listener, bounded()); serve(other, unbounded()); }";

    let temp = tempfile::tempdir()?;
    write_package(
        temp.path(),
        "api",
        "",
        &[("src/lib.rs", aliases), ("src/main.rs", main)],
    )?;
    assert_eq!(
        scan(temp.path())?,
        [(Severity::Warn, "src/main.rs".to_owned(), 5)]
    );

    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"api\", \"server\"]\nresolver = \"2\"\n",
    )?;
    write_package(
        &temp.path().join("api"),
        "api",
        "",
        &[("src/lib.rs", aliases)],
    )?;
    write_package(
        &temp.path().join("server"),
        "server",
        "api = { path = \"../api\" }\n",
        &[("src/main.rs", main)],
    )?;
    let findings = scan(temp.path())?;
    assert_eq!(findings.len(), 1);
    assert_eq!((findings[0].0, findings[0].2), (Severity::Warn, 5));
    Ok(())
}

#[test]
fn workspace_factories_keep_their_callers_coverage() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        r#"[workspace]
members = ["core_api", "users", "server"]
resolver = "2"
"#,
    )?;
    write_package(
        &temp.path().join("core_api"),
        "core_api",
        "",
        &[(
            "src/lib.rs",
            "pub trait Module { fn router(&self) -> Router; }",
        )],
    )?;
    let routes = r#"use core_api::Module;
pub struct Users;
impl Module for Users {
    fn router(&self) -> Router { Router::new().route("/dyn", get(handler)) }
}
impl Users {
    pub fn app() -> Router { Router::new().route("/static", get(handler)) }
}
pub fn api() -> Router { Router::new().route("/macro", get(handler)) }
async fn handler() { db().await; }"#;
    write_package(
        &temp.path().join("users"),
        "users",
        "core_api = { path = \"../core_api\" }",
        &[("src/lib.rs", routes)],
    )?;
    let main = r#"async fn main(ms: Vec<Box<dyn core_api::Module>>) {
        let mut app = users::Users::app().layer(TimeoutLayer::new(LIMIT));
        for m in ms { app = app.merge(m.router()); }
        axum::serve(l, app).await;
        tokio::select! { r = axum::serve(l, users::api()) => r, _ = stop() => Ok(()) }
    }"#;
    write_package(
        &temp.path().join("server"),
        "server",
        "core_api = { path = \"../core_api\" }\nusers = { path = \"../users\" }",
        &[("src/main.rs", main)],
    )?;
    let mut actual = scan(temp.path())?;
    actual.sort_by_key(|finding| finding.2);
    let severities = actual
        .iter()
        .map(|(severity, _, line)| (*severity, *line))
        .collect::<Vec<_>>();
    assert_eq!(severities, [(Severity::Info, 4), (Severity::Info, 9)]);
    Ok(())
}

#[test]
fn associated_calls_use_the_module_in_scope_before_a_workspace_crate(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"users\", \"gateway\"]\nresolver = \"2\"\n",
    )?;
    write_package(
        &temp.path().join("users"),
        "users",
        "",
        &[(
            "src/lib.rs",
            "pub struct Users; impl Users { pub async fn list() {} }",
        )],
    )?;
    let local = r#"pub struct Users;
impl Users {
    pub async fn list() { load().await; }
    pub fn router() -> Router { Router::new().route("/", get(Self::list)) }
}"#;
    let gateway = temp.path().join("gateway");
    write_package(
        &gateway,
        "gateway",
        "",
        &[
            ("src/users.rs", local),
            (
                "src/lib.rs",
                r#"pub mod users;
use users::Users;
pub fn app() -> Router {
    Router::new().nest("/u", Users::router()).layer(TimeoutLayer::new(LIMIT))
}"#,
            ),
        ],
    )?;
    assert_eq!(scan(temp.path())?, []);
    fs::write(gateway.join("src/lib.rs"), "")?;
    fs::write(
        gateway.join("src/main.rs"),
        r#"mod users;
use users::Users;
async fn main() {
    axum::serve(l, Users::router()).await;
    axum::serve(l, Router::new().route("/", get(Users::list))).await;
}"#,
    )?;
    let mut actual = scan(temp.path())?;
    actual.sort();
    assert_eq!(
        actual,
        [
            (Severity::Warn, "gateway/src/main.rs".to_owned(), 5),
            (Severity::Warn, "gateway/src/users.rs".to_owned(), 4),
        ]
    );
    Ok(())
}

#[test]
fn absolute_and_relative_handler_paths_can_target_different_packages(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"users\", \"gateway\"]\nresolver = \"2\"\n",
    )?;
    write_package(
        &temp.path().join("users"),
        "users",
        "",
        &[(
            "src/lib.rs",
            "pub struct Users; impl Users { pub async fn list() {} }",
        )],
    )?;
    write_package(
        &temp.path().join("gateway"),
        "gateway",
        "users = { path = \"../users\" }",
        &[(
            "src/main.rs",
            r#"mod users {
    pub struct Users;
    impl Users { pub async fn list() { load().await; } }
}
async fn main() {
    axum::serve(l, Router::new().route("/local", get(users::Users::list))).await;
    axum::serve(l, Router::new().route("/external", get(::users::Users::list))).await;
}"#,
        )],
    )?;
    assert_eq!(
        scan(temp.path())?,
        [(Severity::Warn, "gateway/src/main.rs".to_owned(), 6)]
    );
    Ok(())
}

#[test]
fn a_function_import_cannot_hide_the_module_of_a_reexport() -> Result<(), Box<dyn std::error::Error>>
{
    let source = r#"mod handlers { pub fn users() {} }
use handlers::users;
mod users {
    pub fn app() -> Router { Router::new().route("/", get(|| async { load().await })) }
}
pub use users::app;"#;
    assert_eq!(
        findings(&[("src/lib.rs", source)])?,
        [(Severity::Warn, "src/lib.rs".to_owned(), 4)]
    );
    Ok(())
}
