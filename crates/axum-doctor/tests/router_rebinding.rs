#![cfg(feature = "unstable-api")]

#[path = "support/cargo_home.rs"]
mod cargo_home;

use std::error::Error;
use std::fs;

use axum_doctor::unstable::{build_project_snapshot, ProjectSnapshot};
use axum_doctor::ScanOptions;
use camino::Utf8PathBuf;
use cargo_home::use_private_cargo_home;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn arguments_see_the_binding_from_before_the_statement() -> TestResult {
    for argument in ["app", "app.clone()", "(app)", "{ app }"] {
        for keyword in ["", "let mut "] {
            let snapshot = snapshot_of(&format!(
                r#"let mut app = Router::new().route("/first", get(show));
                {keyword}app = app.route("/second", get(show)).nest("/copy", {argument}).merge({argument});
                Router::new().merge(app)"#
            ))?;
            assert_eq!(
                paths(&snapshot),
                ["/first", "/second", "/copy/first", "/first"],
                "{keyword}{argument}"
            );
            assert!(
                snapshot.route_index.unresolved_references.is_empty(),
                "{argument}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_alias_keeps_the_routes_it_was_bound_to() -> TestResult {
    let snapshot = snapshot_of(
        r#"let mut app = Router::new().route("/first", get(show));
        let alias = app.clone();
        app = app.route("/second", get(show));
        app = app.nest("/alias", alias);
        Router::new().merge(app)"#,
    )?;
    assert_eq!(paths(&snapshot), ["/first", "/second", "/alias/first"]);
    Ok(())
}

#[test]
fn rebinding_from_another_router_replaces_the_routes() -> TestResult {
    for assignment in ["app = other", "let app = other"] {
        let snapshot = snapshot_of(&format!(
            r#"let mut app = Router::new().route("/first", get(show));
            let other = Router::new().route("/other", get(show));
            {assignment}.route("/second", get(show));
            app = app.route("/third", get(show));
            app"#
        ))?;
        assert_eq!(
            paths(&snapshot),
            ["/other", "/second", "/third"],
            "{assignment}"
        );
    }
    Ok(())
}

#[test]
fn an_unknown_right_hand_side_keeps_the_previous_binding() -> TestResult {
    let snapshot = snapshot_of(
        r#"let mut app = Router::new().route("/first", get(show));
        app = extend(app).route("/lost", get(show));
        app = app.route("/second", get(show));
        app"#,
    )?;
    assert_eq!(paths(&snapshot), ["/first", "/second"]);
    Ok(())
}

#[test]
fn an_unresolved_argument_does_not_stop_later_calls() -> TestResult {
    let snapshot = snapshot_of(
        r#"let mut app = Router::new();
        app = app.nest("/a", unknown()).route("/first", get(show));
        app = app.merge(extend(app)).route("/second", get(show));
        app"#,
    )?;
    assert_eq!(paths(&snapshot), ["/first", "/second"]);
    let references = snapshot
        .route_index
        .unresolved_references
        .iter()
        .map(|unresolved| unresolved.reference.as_str())
        .collect::<Vec<_>>();
    assert_eq!(references, ["unknown()", "extend(app)"]);
    Ok(())
}

#[test]
fn rebinding_keeps_one_router_with_its_calls_in_order() -> TestResult {
    let snapshot = snapshot_of(
        r#"let mut app = Router::new();
        app = app.route("/first", get(show)).layer(inner());
        app = app.nest("/api", Router::new().route("/child", get(show))).with_state(state).layer(outer());
        app = app.route("/last", get(show));
        app"#,
    )?;
    let index = &snapshot.route_index;
    let layers = index
        .routes
        .iter()
        .map(|route| (route.path.as_str(), route.router_layers.join(" ")))
        .collect::<Vec<_>>();
    assert_eq!(
        layers,
        [
            ("/first", "inner() outer()".to_owned()),
            ("/api/child", "outer()".to_owned()),
            ("/last", String::new()),
        ]
    );

    let app = index
        .routers
        .iter()
        .find(|router| router.label.as_deref() == Some("app"))
        .ok_or("missing router app")?;
    assert_eq!(app.span.line, 5);
    let covered = app
        .router_layers
        .iter()
        .map(|layer| (layer.routes_before, layer.routes_after))
        .collect::<Vec<_>>();
    assert_eq!(covered, [(1, 2), (2, 1)]);
    assert_eq!(index.routers.len(), 2);
    Ok(())
}

fn snapshot_of(body: &str) -> Result<ProjectSnapshot, Box<dyn Error>> {
    use_private_cargo_home();
    let temp = tempfile::tempdir()?;
    let root = Utf8PathBuf::from_path_buf(temp.path().to_path_buf())
        .map_err(|path| format!("path is not UTF-8: {}", path.display()))?;
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("axum/src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"rebinding\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\naxum = { path = \"axum\" }\n",
    )?;
    fs::write(
        root.join("axum/Cargo.toml"),
        "[package]\nname = \"axum\"\nversion = \"0.8.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(root.join("axum/src/lib.rs"), "")?;
    fs::write(
        root.join("src/lib.rs"),
        format!(
            "use axum::{{routing::get, Router}};\n\
            async fn show() {{}}\n\
            fn extend(router: Router) -> Router {{ router }}\n\
            pub fn api() -> Router {{\n{body}\n}}\n"
        ),
    )?;
    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        offline: true,
        ..ScanOptions::default()
    })?;
    Ok(snapshot)
}

fn paths(snapshot: &ProjectSnapshot) -> Vec<&str> {
    snapshot
        .route_index
        .routes
        .iter()
        .map(|route| route.path.as_str())
        .collect()
}
