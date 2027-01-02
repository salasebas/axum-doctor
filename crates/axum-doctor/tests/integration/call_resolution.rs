use std::error::Error;

use crate::support::cases::check_cases;
use crate::support::findings;

const MODULES: &str = "mod slow { pub async fn work() { std::thread::sleep(PAUSE); } }
mod quick { pub async fn work() {} }";

#[test]
fn a_call_through_a_reexport_reaches_the_function_it_names() -> Result<(), Box<dyn Error>> {
    let cases = [
        (
            "renamed module",
            "mod http { pub use super::slow as server; }",
            "http::server::work",
            1,
        ),
        (
            "renamed module with another function",
            "mod http { pub use super::quick as server; }",
            "http::server::work",
            0,
        ),
        (
            "module named by self in a group",
            "mod http { pub use super::slow::{self}; }",
            "http::slow::work",
            1,
        ),
        (
            "module renamed by self in a group",
            "mod http { pub use super::slow::{self as server}; }",
            "http::server::work",
            1,
        ),
        (
            "module inside a re-exported module",
            "mod http { pub use super::api as v1; } mod api { pub use super::slow as server; }",
            "http::v1::server::work",
            1,
        ),
        (
            "function renamed by its re-export",
            "mod http { pub use super::slow::work as task; }",
            "http::task",
            1,
        ),
        (
            "glob",
            "mod http { pub use super::slow::*; }",
            "http::work",
            1,
        ),
        (
            "another module in tests",
            "mod http {
                #[cfg(test)] pub use super::quick as server;
                #[cfg(not(test))] pub use super::slow as server;
            }",
            "http::server::work",
            1,
        ),
        (
            "two targets in the project",
            "mod http {
                #[cfg(feature = \"a\")] pub use super::slow as server;
                #[cfg(not(feature = \"a\"))] pub use super::quick as server;
            }",
            "http::server::work",
            0,
        ),
        (
            "two targets and one outside the project",
            "mod http {
                #[cfg(feature = \"a\")] pub use super::slow as server;
                #[cfg(not(feature = \"a\"))] pub use sdk::slow as server;
            }",
            "http::server::work",
            0,
        ),
        (
            "cycle",
            "mod http { pub use super::api::server; pub use super::api; }
            mod api { pub use super::http::server; pub use super::http; }",
            "http::server::work",
            0,
        ),
        (
            "two targets imported by the module that uses them",
            "#[cfg(feature = \"a\")] use self::slow::{self as server};
            #[cfg(not(feature = \"a\"))] use self::quick::{self as server};",
            "server::work",
            0,
        ),
        (
            "module and function imported under one name",
            "use self::slow as server; use self::quick::work as server;",
            "server::work",
            1,
        ),
        (
            "function that shares its name with a module imported through self",
            "mod helpers { pub mod task {} pub use super::slow::work as task; }
            use helpers::task::{self};
            async fn task() {}",
            "task",
            0,
        ),
        (
            "local module before a root re-export",
            "use quick as api; mod inner { mod api { pub use crate::slow::work; } pub async fn run() { api::work().await } }",
            "inner::run",
            1,
        ),
        (
            "method of an aliased type",
            "struct Jobs; type Alias = crate::Jobs; impl Jobs { async fn run() { slow::work().await } }",
            "Alias::run",
            1,
        ),
    ];
    check_cases(
        &cases,
        |(name, _, _, _)| (*name).to_owned(),
        |(_, reexport, call, expected), _| {
            let source = format!(
                "use axum::{{routing::get, Router}};
                {MODULES}
                {reexport}
                pub fn app() -> Router {{ Router::new().route(\"/\", get(handler)) }}
                async fn handler() {{ {call}().await; }}"
            );
            let found = findings(&[("src/lib.rs", &source)], "AXD1005", "")?;
            assert_eq!(found.len(), *expected, "{found:?}");
            Ok(())
        },
    )
}

#[test]
fn repeated_reexports_that_lengthen_a_path_are_followed_once() -> Result<(), Box<dyn Error>> {
    let reexports = "#[cfg(feature = \"a\")] pub use router::router;\n".repeat(8);
    let source = format!(
        "use axum::{{routing::get, Router}};
        mod router {{ pub fn router() {{}} }}
        {reexports}
        pub fn app() -> Router {{ Router::new().route(\"/\", get(handler)) }}
        async fn handler() {{ router::missing().await; std::thread::sleep(PAUSE); }}"
    );
    assert_eq!(
        findings(&[("src/lib.rs", &source)], "AXD1005", "")?.len(),
        1
    );
    Ok(())
}

#[test]
fn clients_are_found_in_the_functions_a_handler_reaches() -> Result<(), Box<dyn Error>> {
    let cases = [
        ("function", "load().await;", 1),
        ("method of an argument", "api.load().await;", 1),
        ("macro argument", "tokio::join!(load(), other());", 1),
        ("cached", "CLIENT.get_or_init(build);", 0),
        ("cached in a closure", "CLIENT.get_or_init(|| build());", 0),
        ("test code", "#[cfg(test)] load().await;", 0),
        ("another function", "other().await;", 0),
    ];
    check_cases(
        &cases,
        |(name, _, _)| (*name).to_owned(),
        |(_, body, expected), _| {
            let source = format!(
                "use axum::{{routing::get, Router}};
                pub fn app() -> Router {{ Router::new().route(\"/\", get(handler)) }}
                async fn handler(api: Api) {{ {body} }}
                async fn load() {{ build(); }}
                async fn other() {{}}
                fn build() -> reqwest::Client {{ reqwest::Client::new() }}
                struct Api;
                impl Api {{ async fn load(&self) {{ build(); }} }}
                struct Cache;
                impl Cache {{ async fn load(&self) {{}} }}"
            );
            let found = findings(&[("src/lib.rs", &source)], "AXD6001", "")?;
            assert_eq!(found.len(), *expected, "{found:?}");
            Ok(())
        },
    )
}

#[test]
fn blocking_work_shared_by_handlers_is_reported_once() -> Result<(), Box<dyn Error>> {
    let source = "use axum::{routing::post, Router};
        fn app() -> Router { Router::new().route(\"/a\", post(login)).route(\"/b\", post(confirm)).route(\"/c\", post(wait)) }
        async fn login(body: String) { check(&body); }
        async fn confirm(body: String) { check(&body); }
        async fn wait(body: String) { check(&body); pause(); }
        fn check(body: &str) -> bool { bcrypt::verify(body, HASH).unwrap() }
        fn pause() { std::thread::sleep(PAUSE); }";
    let lines = findings(&[("src/lib.rs", source)], "AXD1005", "")?
        .into_iter()
        .filter_map(|finding| Some(finding.span?.line))
        .collect::<Vec<_>>();
    assert_eq!(lines, [3, 5]);
    Ok(())
}
