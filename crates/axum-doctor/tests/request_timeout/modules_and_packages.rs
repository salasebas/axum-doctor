use std::fs;

use axum_doctor::Severity;

use super::{scan, write_package};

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
fn type_aliases_resolve_across_targets_and_packages() -> Result<(), Box<dyn std::error::Error>> {
    let aliases = "pub type Deadline = tower_http::timeout::TimeoutLayer;
        pub type AppRouter = axum::Router;";
    let main = "use api::{AppRouter, Deadline};
        fn bounded() -> AppRouter {
            axum::Router::new().route(\"/\", get(handler)).layer(Deadline::new(LIMIT))
        }
        fn unbounded() -> AppRouter { AppRouter::new().route(\"/\", get(handler)) }";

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
