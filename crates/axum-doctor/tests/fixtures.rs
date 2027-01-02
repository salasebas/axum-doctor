#[path = "support/fixture.rs"]
mod fixture;
#[path = "support/lockfile.rs"]
mod lockfile;
#[path = "support/stubs.rs"]
mod stubs;
mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{panic, thread};

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::{run_check, Diagnostic, OutputFormat, Profile, ScanOptions, Severity, Summary};
use camino::{Utf8Path, Utf8PathBuf};
use fixture::copy_fixture;
use lockfile::lock_dependencies;
use serde::Deserialize;
#[cfg(feature = "unstable-api")]
use stubs::stub_dependencies;

const EXPECTATIONS_FILE: &str = "expected-diagnostics.json";
const OFF_BY_DEFAULT: [&str; 18] = [
    "AXD1003", "AXD2001", "AXD2006", "AXD2007", "AXD2010", "AXD3001", "AXD3002", "AXD3003",
    "AXD3004", "AXD3005", "AXD4003", "AXD6001", "AXD6002", "AXD7002", "AXD7003", "AXD8002",
    "AXD9001", "AXD11003",
];

#[test]
fn catalog_lists_the_rules_that_are_off_by_default() -> Result<(), Box<dyn std::error::Error>> {
    let off = built_in_rules()?
        .into_iter()
        .filter(|rule| !rule.enabled_by_default)
        .map(|rule| rule.id)
        .collect::<BTreeSet<_>>();
    assert_eq!(off, BTreeSet::from(OFF_BY_DEFAULT.map(String::from)));
    Ok(())
}

#[test]
fn a_locked_fixture_can_be_scanned_but_not_resolved() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("module_resolution")?;
    let root = temp.path();
    for (path, text) in [
        (
            ".cargo/config.toml",
            "[source.crates-io]\nreplace-with = 'vendored'\n\
             [source.vendored]\ndirectory = 'vendor'\n",
        ),
        (
            "vendor/axum/Cargo.toml",
            "[package]\nname = 'axum'\nversion = '0.8.0'\nedition = '2021'\n",
        ),
        ("vendor/axum/src/lib.rs", ""),
        (
            "vendor/axum/.cargo-checksum.json",
            r#"{"files":{},"package":"published"}"#,
        ),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().ok_or("file without a parent")?)?;
        fs::write(path, text)?;
    }
    let lock = fs::read(root.join("Cargo.lock"))?;
    let run = |args: &[&str]| -> Result<_, Box<dyn std::error::Error>> {
        Ok(std::process::Command::cargo_bin("cargo-axum-doctor")?
            .current_dir(root)
            .args(args)
            .output()?)
    };

    let scan = run(&["check", "--fail-on", "off"])?;
    assert!(scan.status.success(), "{scan:?}");
    assert_eq!(fs::read(root.join("Cargo.lock"))?, lock);

    let resolution = run(&["inspect", "deps"])?;
    let stderr = String::from_utf8(resolution.stderr)?;
    assert!(!resolution.status.success(), "{stderr}");
    assert!(stderr.contains("checksum for `axum v0.8.0`"), "{stderr}");
    Ok(())
}

#[test]
fn fixtures_report_no_opt_in_rule_by_default() -> Result<(), Box<dyn std::error::Error>> {
    for_each_fixture(|case| {
        let temp = copy_fixture(fixture_name(case)?)?;
        let report = run_check(&ScanOptions {
            manifest_path: Some(utf8_path(temp.path())?.join("Cargo.toml")),
            profile: Some(Profile::Prod),
            ..ScanOptions::default()
        })?;
        let unexpected = report
            .diagnostics
            .iter()
            .filter(|diagnostic| OFF_BY_DEFAULT.contains(&diagnostic.id.as_str()))
            .map(|diagnostic| diagnostic.id.as_str())
            .collect::<Vec<_>>();
        assert!(unexpected.is_empty(), "{}: {unexpected:?}", case.display());
        Ok(())
    })
}

#[test]
fn fixture_expectations_match() -> Result<(), Box<dyn std::error::Error>> {
    for_each_fixture(run_fixture_case)
}

fn for_each_fixture(
    check: impl Fn(&Path) -> Result<(), Box<dyn std::error::Error>> + Sync,
) -> Result<(), Box<dyn std::error::Error>> {
    let fixtures_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let cases = fixture_case_dirs(&fixtures_root)?;
    let next = AtomicUsize::new(0);
    let run_cases = || {
        let mut failures = Vec::new();
        while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Err(error) = check(case) {
                failures.push(format!("{}: {error}", case.display()));
            }
        }
        failures
    };
    let failures = thread::scope(|scope| {
        let workers = (0..thread::available_parallelism()?.get())
            .map(|_| scope.spawn(run_cases))
            .collect::<Vec<_>>();
        let failures = workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| panic::resume_unwind(panic))
            })
            .collect::<Vec<_>>();
        Ok::<_, std::io::Error>(failures)
    })?;
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failure(failures.join("\n\n")))
    }
}

fn fixture_name(case: &Path) -> Result<&str, Box<dyn std::error::Error>> {
    case.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| failure(format!("fixture path is not UTF-8: {}", case.display())))
}

#[cfg(feature = "unstable-api")]
#[test]
fn router_constructors_preserve_routes_and_layer_order() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("router_constructors")?;
    stub_dependencies(temp.path())?;
    let (snapshot, _) = axum_doctor::unstable::build_project_snapshot(&ScanOptions {
        manifest_path: Some(utf8_path(temp.path())?.join("Cargo.toml")),
        ..ScanOptions::default()
    })?;
    let routes = &snapshot.route_index.routes;
    assert_eq!(routes.len(), 6, "{routes:?}");
    for [a, b] in routes.as_chunks::<2>().0 {
        assert_eq!((a.method.as_str(), a.path.as_str()), ("GET", "/a"));
        assert_eq!(a.router_layers, ["axum::Extension(42)"]);
        assert_eq!((b.method.as_str(), b.path.as_str()), ("GET", "/b"));
        assert!(b.router_layers.is_empty());
    }
    Ok(())
}

#[test]
fn router_constructors_respect_block_imports() -> Result<(), Box<dyn std::error::Error>> {
    let stdout = inspect_router_source(
        r#"
        use axum::{Router, Router as App, routing::get};
        mod child {
            use super::Router;
            fn app() -> Router { Router::new().route("/existing", get(show)) }
        }
        fn unrelated<App: Other>() -> App {
            App::default().route("/generic", get(show))
        }
        fn local() -> axum::Router {
            type Router = axum::Router;
            Router::new().route("/local", get(show))
        }
        fn app() {
            #[cfg(test)]
            use other::App;
            let a = { use other::App; App::new().route("/shadow", get(show)) };
            let b = { use axum::Router as Nested; Nested::new().route("/nested", get(show)) };
            let c = App::new().route("/outer", get(show));
            let d = Nested::new().route("/leaked", get(show));
            let e = other::App::new().route("/qualified", get(show));
            let f = App::default(1).route("/argument", get(show));
            let g = { use ::axum::routing::Router; Router::new().route("/routing", get(show)) };
            let h = { struct App; App::new().route("/local-type", get(show)) };
        }
        "#,
    )?;
    let paths = stdout
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        ["/existing", "/local", "/nested", "/outer", "/routing"],
        "{stdout}"
    );
    Ok(())
}

#[test]
fn router_constructors_inside_returned_ok() -> Result<(), Box<dyn std::error::Error>> {
    let stdout = inspect_router_source(
        r#"
        use axum::{Router as AxumRouter, routing::get};
        async fn health() {}
        fn app() -> Result<AxumRouter, Error> {
            Ok(AxumRouter::new().route("/-/health", get(health)))
        }
        fn explicit() -> Result<axum::Router, Error> {
            return Ok(axum::Router::default().route("/explicit", get(health)));
        }
        fn caller() {
            let result = Ok(axum::Router::new().route("/local", get(health)));
            axum::Router::new().nest("/prefix", app())
        }
        fn wrapped() { wrap(axum::Router::new().route("/wrapped", get(health))) }
        fn qualified() { other::Ok(axum::Router::new().route("/qualified", get(health))) }
        fn multiple() { Ok(axum::Router::new().route("/multiple", get(health)), 1) }
        "#,
    )?;
    let paths = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("GET")?.split_whitespace().next())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["/-/health", "/explicit"], "{stdout}");
    assert!(
        stdout.contains("UNRESOLVED") && stdout.contains("app()"),
        "{stdout}"
    );
    Ok(())
}

fn inspect_router_source(source: &str) -> Result<String, Box<dyn std::error::Error>> {
    let temp = copy_fixture("router_constructors")?;
    fs::write(temp.path().join("src/lib.rs"), source)?;
    inspect_routes(temp.path())
}

#[cfg(feature = "unstable-api")]
#[test]
fn services_count_once_per_layer() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("route_registrations")?;
    stub_dependencies(temp.path())?;
    let (snapshot, _) = axum_doctor::unstable::build_project_snapshot(&ScanOptions {
        manifest_path: Some(utf8_path(temp.path())?.join("Cargo.toml")),
        ..ScanOptions::default()
    })?;
    let index = snapshot.route_index;
    assert!(index.unresolved_references.is_empty());
    let mut route_layers = Vec::new();
    let mut router_layers = Vec::new();
    for router in index.routers.iter().filter(|r| !r.route_layers.is_empty()) {
        assert!(router.routes.is_empty());
        for layer in &router.route_layers {
            route_layers.push((layer.routes_before, layer.routes_after));
        }
        for layer in &router.router_layers {
            router_layers.push((layer.routes_before, layer.routes_after));
        }
    }
    route_layers.sort_unstable();
    router_layers.sort_unstable();
    assert_eq!(route_layers, [(0, 0), (1, 1), (2, 0)]);
    assert_eq!(router_layers, [(1, 1), (2, 0), (2, 0)]);
    Ok(())
}

fn router_ext_project(source: &str) -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let temp = copy_fixture("route_registrations")?;
    fs::write(temp.path().join("src/lib.rs"), source)?;
    Ok(temp)
}

#[test]
fn router_ext_registers_routes_only_after_the_call() -> Result<(), Box<dyn std::error::Error>> {
    let temp = router_ext_project(
        r#"fn early() { Router::new().route_layer(auth()).typed_get(show) }
fn unrelated() { Router::new().typed_custom(show).route_layer(auth()) }
fn other_trait() { Router::new().route_with_tsr("/x", "b", "c").route_layer(auth()) }
mod local {
    trait Toggle { fn typed_get(self, enabled: bool) -> Self; }
    impl Toggle for Router { fn typed_get(self, _: bool) -> Self { self } }
    fn empty() { Router::new().typed_get(true).route_layer(auth()) }
}
fn typed() { Router::new().typed_get(show).route_layer(auth()) }
fn redirect() { Router::new().route_with_tsr("/items", get(show)).route_layer(auth()) }
fn service() { Router::new().route_service_with_tsr("/files", svc).route_layer(auth()) }
fn nested() { Router::new().nest("/api", Router::new().typed_post(create)).route_layer(auth()) }
fn merged() { Router::new().merge(Router::new().route_with_tsr("/docs", get(show))).route_layer(auth()) }
"#,
    )?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(utf8_path(temp.path())?.join("Cargo.toml")),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    let lines = report
        .diagnostics
        .iter()
        .filter(|d| d.id == "AXD2011")
        .map(|d| d.span.as_ref().map(|s| s.line))
        .collect::<Vec<_>>();
    assert_eq!(lines, [Some(1), Some(2), Some(3), Some(7)]);
    Ok(())
}

#[cfg(feature = "unstable-api")]
#[test]
fn router_ext_counts_registrations_across_layers() -> Result<(), Box<dyn std::error::Error>> {
    let temp = router_ext_project(
        r#"fn app() {
            let typed = Router::new()
                .typed_get(show).typed_post(create).typed_put(replace)
                .typed_patch(edit).typed_delete(remove).typed_head(head)
                .typed_options(options).typed_trace(trace).typed_connect(connect);
            Router::new()
                .route_layer(first())
                .nest("/api", typed)
                .route_layer(second())
                .merge(Router::new().route_service_with_tsr("/assets", svc))
                .layer(third())
                .route_with_tsr(path(), get(show))
                .route_layer(fourth())
                .route_service_with_tsr(files(), svc)
        }"#,
    )?;
    stub_dependencies(temp.path())?;
    let (snapshot, _) = axum_doctor::unstable::build_project_snapshot(&ScanOptions {
        manifest_path: Some(utf8_path(temp.path())?.join("Cargo.toml")),
        ..ScanOptions::default()
    })?;
    let index = snapshot.route_index;
    let app = index
        .routers
        .iter()
        .find(|r| !r.router_layers.is_empty())
        .ok_or("missing app")?;
    let counts = app
        .route_layers
        .iter()
        .map(|l| (l.routes_before, l.routes_after))
        .collect::<Vec<_>>();
    assert_eq!(counts, [(0, 15), (9, 6), (13, 2)]);
    let layer = &app.router_layers[0];
    assert_eq!((layer.routes_before, layer.routes_after), (11, 4));
    assert_eq!(index.routes.len(), 1);
    let references = app
        .unresolved_references
        .iter()
        .map(|u| u.reference.as_str())
        .collect::<Vec<_>>();
    assert_eq!(references, ["path()", "files()"]);
    Ok(())
}

#[test]
fn inspect_router_ext_routes() -> Result<(), Box<dyn std::error::Error>> {
    let temp = router_ext_project(
        r#"fn app() {
            Router::new()
                .typed_get(items)
                .nest("/api", Router::new().route_with_tsr("/items", get(list).post(create)))
                .route_with_tsr("/docs//", get(docs))
                .route_with_tsr("/", get(root))
                .route_service_with_tsr("/health", svc)
                .route_with_tsr("/mapped", routes.get("items").cloned().unwrap())
        }"#,
    )?;
    let stdout = inspect_routes(temp.path())?;
    let mut lines = stdout.lines();
    assert!(
        lines.next().is_some_and(|line| line.contains("partial")),
        "{stdout}"
    );
    let routes = lines
        .map(|line| line.split_whitespace().take(3).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(
        routes,
        [
            ["GET", "/api/items", "list"],
            ["POST", "/api/items", "create"],
            ["ANY", "/api/items/", "-"],
            ["GET", "/docs//", "docs"],
            ["ANY", "/docs/", "-"],
            ["ANY", "/health/", "-"],
            ["ANY", "/mapped/", "-"],
            ["UNRESOLVED", "Route", "typed_get(items)"],
            ["UNRESOLVED", "Route", r#""/health""#],
            [
                "UNRESOLVED",
                "Route",
                r#"routes.get("items").cloned().unwrap()"#
            ],
        ],
        "{stdout}"
    );
    Ok(())
}

#[test]
fn factory_and_local_bindings_keep_the_extended_router() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("utoipa_routes")?;
    let base = r#"fn base() -> OpenApiRouter { OpenApiRouter::new().route("/known", get(show)) }"#;
    let api = "fn api() -> OpenApiRouter { base().routes(routes!(health)) }";
    let app = r#"
        fn app() {
            let initial = api();
            let router = initial.route("/extra/:id", get(show));
            serve(router);
        }
    "#;
    for source in [
        format!("{base}\n{api}\n{app}"),
        format!("{app}\n{api}\n{base}"),
    ] {
        fs::write(temp.path().join("src/lib.rs"), source)?;
        let stdout = inspect_routes(temp.path())?;
        assert_eq!(stdout.matches("/known").count(), 1, "{stdout}");
        assert_eq!(stdout.matches("/extra/:id").count(), 1, "{stdout}");
        assert_eq!(stdout.matches("UNRESOLVED").count(), 1, "{stdout}");
    }
    Ok(())
}

#[test]
fn repeated_factories_keep_duplicates_scoped_to_one_router(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("utoipa_routes")?;
    fs::write(
        temp.path().join("src/lib.rs"),
        r#"
        fn base() -> OpenApiRouter {
            OpenApiRouter::new()
                .nest("/api", OpenApiRouter::new().route("/known", get(show)))
                .merge(OpenApiRouter::new().route("/other", get(show)))
                .routes(routes!(list))
        }
        fn first() -> OpenApiRouter { base() }
        fn second() -> OpenApiRouter { base().route("/api/known", get(other)) }
    "#,
    )?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(utf8_path(temp.path())?.join("Cargo.toml")),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    let duplicates = report
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.id == "AXD2003")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        duplicates,
        ["This router registers `GET /api/known` 2 times."]
    );
    let stdout = inspect_routes(temp.path())?;
    assert_eq!(stdout.matches("UNRESOLVED").count(), 1, "{stdout}");
    Ok(())
}

#[test]
fn inspect_routes_only_lists_production_routes() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("production_routes")?;
    let stdout = inspect_routes(temp.path())?;
    let routes = stdout
        .lines()
        .map(|line| line.split_whitespace().take(2).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(routes, [["GET", "/ready"], ["POST", "/café"]], "{stdout}");
    Ok(())
}

#[test]
fn inspect_partial_utoipa_routes() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("utoipa_routes")?;
    let stdout = inspect_routes(temp.path())?;
    assert!(stdout.contains("partial"), "{stdout}");
    assert_eq!(stdout.matches("/users/:id").count(), 1, "{stdout}");
    assert_eq!(stdout.matches("UNRESOLVED").count(), 2, "{stdout}");
    for line in [6, 7] {
        assert!(
            stdout.contains(&format!("source=src/lib.rs:{line}")),
            "{stdout}"
        );
    }
    Ok(())
}

fn inspect_routes(dir: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(dir)
        .args(["inspect", "routes"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn endpoint_checks_use_each_packages_route_coverage() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = utf8_path(temp.path())?;
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
    )?;
    for (name, source) in [
        (
            "partial",
            r#"
            fn app() {
                let (router, _): (Router, OpenApi) = OpenApiRouter::new()
                    .routes(utoipa_axum::routes!(list, create))
                    .route_layer(auth())
                    .split_for_parts();
                router.route("/health", get(health))
            }
        "#,
        ),
        (
            "dynamic",
            r#"
            fn app() {
                Router::new().route("/items", get(list)).route(path(), get(health))
            }
        "#,
        ),
        (
            "opaque",
            r#"
            fn app() {
                Router::new().route("/items", get(list)).route("/health", methods())
            }
        "#,
        ),
        (
            "redirect_service",
            r#"
            fn app() {
                Router::new().route_service_with_tsr("/health", svc)
            }
        "#,
        ),
        (
            "unknown",
            r#"
            fn extend(router: OpenApiRouter) -> OpenApiRouter {
                router.route_layer(auth()).routes(routes!(list))
            }
        "#,
        ),
        (
            "empty",
            r#"
            fn app() -> OpenApiRouter {
                OpenApiRouter::new().route_layer(auth()).routes(routes!(list))
            }
        "#,
        ),
        (
            "complete",
            r#"
            fn app() {
                let _other = catalog.routes(items);
                Router::new().route("/items", get(list))
            }
        "#,
        ),
    ] {
        let package = root.join("crates").join(name);
        fs::create_dir_all(package.join("src"))?;
        fs::write(
            package.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n[dependencies]\naxum = \"0.8\"\n"),
        )?;
        fs::write(package.join("src/lib.rs"), source)?;
    }

    lock_dependencies(temp.path())?;
    support::enable_rules(temp.path(), &OFF_BY_DEFAULT)?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        workspace: true,
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    let packages = |id: &str| {
        report
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.id == id)
            .map(|diagnostic| diagnostic.package.as_deref())
            .collect::<Vec<_>>()
    };
    assert_eq!(packages("AXD2006"), [Some("complete")]);
    assert_eq!(packages("AXD2007"), [Some("complete")]);
    assert_eq!(packages("AXD2010"), [Some("partial")]);
    assert_eq!(packages("AXD2011"), [Some("empty")]);
    Ok(())
}

#[test]
fn dbg_severity_is_independent_from_server_prints() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("print_contexts")?;
    let exit_code = |profile: &str,
                     prints: &str,
                     dbg: &str|
     -> Result<_, Box<dyn std::error::Error>> {
        fs::write(
                temp.path().join("axum-doctor.toml"),
                format!("version = 1\n[rules]\nAXD0003 = \"off\"\nAXD1003 = \"off\"\nAXD4003 = \"{prints}\"\nAXD4004 = \"{dbg}\"\n"),
            )?;
        let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
            .current_dir(temp.path())
            .args(["check", "--profile", profile])
            .output()?;
        Ok(output.status.code())
    };
    for (profile, prints, dbg, expected) in [
        ("ci", "info", "warn", 1),
        ("ci", "off", "warn", 1),
        ("ci", "info", "off", 0),
        ("ci", "warn", "off", 1),
        ("prod", "info", "warn", 0),
        ("prod", "info", "error", 1),
    ] {
        assert_eq!(
            exit_code(profile, prints, dbg)?,
            Some(expected),
            "{profile}: AXD4003={prints}, AXD4004={dbg}"
        );
    }
    Ok(())
}

#[test]
fn missing_lockfile_fixture_expectation_matches() -> Result<(), Box<dyn std::error::Error>> {
    let case = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("missing_lockfile");
    run_fixture_case(&case)
}

#[test]
fn verbose_scan_lists_only_selected_packages() -> Result<(), Box<dyn std::error::Error>> {
    let temp = copy_fixture("workspace_rule_findings")?;
    for args in [&[][..], &["--exclude", "workspace-rule-app-one"]] {
        let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
            .current_dir(temp.path())
            .args([
                "check",
                "--offline",
                "--profile",
                "ci",
                "--format",
                "human",
                "--fail-on",
                "warn",
                "--workspace",
                "--verbose",
            ])
            .args(args)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout)?;
        assert!(stdout.contains("workspace-rule-app-two"), "{stdout}");
        assert_eq!(
            stdout.contains("workspace-rule-app-one"),
            args.is_empty(),
            "{stdout}"
        );
    }
    Ok(())
}

#[test]
fn retired_ids_are_explainable_but_never_reused() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = built_in_rules()?;
    for id in [
        "AXD0002", "AXD0005", "AXD1001", "AXD1004", "AXD4001", "AXD11002", "AXD12001",
    ] {
        assert!(!catalog.iter().any(|rule| rule.id == id), "{id}");
        let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
            .args(["explain", id])
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let explanation = String::from_utf8(output.stdout)?;
        assert!(
            explanation.contains(id) && explanation.contains("Retired"),
            "{explanation}"
        );
        let json = std::process::Command::cargo_bin("cargo-axum-doctor")?
            .args(["explain", id, "--format", "json"])
            .output()?;
        assert!(json.status.success(), "{json:?}");
        let entry: serde_json::Value = serde_json::from_slice(&json.stdout)?;
        assert_eq!(entry["id"], id);
        assert_eq!(entry["retired"], true);
        assert_eq!(entry["explanation"], explanation);
    }
    Ok(())
}

#[test]
fn fixture_inventory_covers_built_in_rule_ids() -> Result<(), Box<dyn std::error::Error>> {
    let fixtures_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let expected_ids = fixture_expected_rule_ids(&fixtures_root)?;
    let catalog_ids = built_in_rules()?
        .into_iter()
        .map(|rule| rule.id)
        .collect::<BTreeSet<_>>();
    let missing_ids = catalog_ids
        .difference(&expected_ids)
        .cloned()
        .collect::<Vec<_>>();

    if !missing_ids.is_empty() {
        return Err(failure(format!(
            "fixture inventory is missing positive expectations for built-in rules: {}\n\
             add each rule to a fixture `{EXPECTATIONS_FILE}` `expect` entry, or document why \
             non-fixture coverage is intentional",
            missing_ids.join(", ")
        )));
    }

    Ok(())
}

fn fixture_case_dirs(root: &Path) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let mut cases = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if path.join("Cargo.toml").is_file() {
            cases.push(path);
        }
    }
    cases.sort();
    Ok(cases)
}

fn fixture_expected_rule_ids(root: &Path) -> Result<BTreeSet<String>, Box<dyn std::error::Error>> {
    let mut ids = BTreeSet::new();
    for case in fixture_case_dirs(root)? {
        let expectation_path = case.join(EXPECTATIONS_FILE);
        if !expectation_path.is_file() {
            continue;
        }
        let expectation_text = fs::read_to_string(&expectation_path)?;
        let expectations: FixtureExpectations = serde_json::from_str(&expectation_text)?;
        for expected in expectations.expect {
            ids.insert(expected.id);
        }
    }
    Ok(ids)
}

fn built_in_rules() -> Result<Vec<RuleCatalogEntry>, Box<dyn std::error::Error>> {
    let output = std::process::Command::cargo_bin("cargo-axum-doctor")?
        .arg("rules")
        .arg("--format")
        .arg("json")
        .output()?;
    if !output.status.success() {
        return Err(failure(format!(
            "`cargo-axum-doctor rules --format json` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }

    Ok(serde_json::from_slice(&output.stdout)?)
}

fn run_fixture_case(case: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let name = fixture_name(case)?;
    let expectation_path = case.join(EXPECTATIONS_FILE);
    if !expectation_path.is_file() {
        return Err(failure(format!(
            "fixture `{name}` is missing `{EXPECTATIONS_FILE}`"
        )));
    }

    let expectation_text = fs::read_to_string(&expectation_path)?;
    let expectations: FixtureExpectations = serde_json::from_str(&expectation_text)?;
    if expectations.version != 1 {
        return Err(failure(format!(
            "fixture `{name}` uses unsupported expectation version {}",
            expectations.version
        )));
    }

    let temp = copy_fixture(name)?;
    support::enable_rules(temp.path(), &OFF_BY_DEFAULT)?;

    let fixture_root = utf8_path(temp.path())?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(fixture_root.join("Cargo.toml")),
        format: Some(OutputFormat::Json),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;

    assert_diagnostics(name, &fixture_root, &expectations, &report.diagnostics)?;
    assert_summary(name, &expectations.summary, &report.summary)?;

    Ok(())
}

fn assert_diagnostics(
    fixture: &str,
    fixture_root: &Utf8Path,
    expectations: &FixtureExpectations,
    actual: &[Diagnostic],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut matched = vec![false; actual.len()];

    for expected in &expectations.expect {
        let Some(index) = actual.iter().enumerate().find_map(|(index, diagnostic)| {
            (!matched[index] && expected.matches(diagnostic, fixture_root)).then_some(index)
        }) else {
            return Err(failure(format!(
                "fixture `{fixture}` is missing expected diagnostic {}\nactual diagnostics:\n{}",
                expected.describe(),
                actual_diagnostics(actual, fixture_root)
            )));
        };
        matched[index] = true;
    }

    for absent in &expectations.absent {
        if let Some(diagnostic) = actual
            .iter()
            .find(|diagnostic| absent.matches(diagnostic, fixture_root))
        {
            return Err(failure(format!(
                "fixture `{fixture}` reported forbidden diagnostic {}\nmatched actual diagnostic:\n{}\nactual diagnostics:\n{}",
                absent.describe(),
                diagnostic_summary(diagnostic, fixture_root),
                actual_diagnostics(actual, fixture_root)
            )));
        }
    }

    if !expectations.allow_extra_diagnostics {
        let extras = actual
            .iter()
            .enumerate()
            .filter_map(|(index, diagnostic)| (!matched[index]).then_some(diagnostic))
            .map(|diagnostic| diagnostic_summary(diagnostic, fixture_root))
            .collect::<Vec<_>>();
        if !extras.is_empty() {
            return Err(failure(format!(
                "fixture `{fixture}` reported unexpected diagnostics:\n{}\nexpected diagnostics:\n{}",
                extras.join("\n"),
                expected_diagnostics(&expectations.expect)
            )));
        }
    }

    Ok(())
}

fn assert_summary(
    fixture: &str,
    expected: &ExpectedSummary,
    actual: &Summary,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(suppressed) = expected.suppressed {
        if actual.suppressed != suppressed {
            return Err(failure(format!(
                "fixture `{fixture}` expected {suppressed} suppressed diagnostics, got {}",
                actual.suppressed
            )));
        }
    }

    if let Some(baseline_ignored) = expected.baseline_ignored {
        if actual.baseline_ignored != baseline_ignored {
            return Err(failure(format!(
                "fixture `{fixture}` expected {baseline_ignored} baseline-ignored diagnostics, got {}",
                actual.baseline_ignored
            )));
        }
    }

    if let Some(baseline_stale) = expected.baseline_stale {
        if actual.baseline_stale != baseline_stale {
            return Err(failure(format!(
                "fixture `{fixture}` expected {baseline_stale} stale baseline items, got {}",
                actual.baseline_stale
            )));
        }
    }

    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureExpectations {
    version: u8,
    #[serde(default)]
    expect: Vec<ExpectedDiagnostic>,
    #[serde(default)]
    absent: Vec<ExpectedDiagnostic>,
    #[serde(default)]
    allow_extra_diagnostics: bool,
    #[serde(default)]
    summary: ExpectedSummary,
}

#[derive(Debug, Deserialize)]
struct RuleCatalogEntry {
    id: String,
    enabled_by_default: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedDiagnostic {
    id: String,
    severity: Option<Severity>,
    file_suffix: Option<String>,
    line: Option<usize>,
    message_contains: Option<String>,
}

impl ExpectedDiagnostic {
    fn matches(&self, actual: &Diagnostic, fixture_root: &Utf8Path) -> bool {
        if actual.id != self.id {
            return false;
        }
        if self
            .severity
            .is_some_and(|severity| actual.severity != severity)
        {
            return false;
        }
        if self.line.is_some_and(|line| {
            actual
                .span
                .as_ref()
                .map(|span| span.line != line)
                .unwrap_or(true)
        }) {
            return false;
        }
        if self.file_suffix.as_ref().is_some_and(|suffix| {
            actual
                .span
                .as_ref()
                .map(|span| !normalized_file(&span.file, fixture_root).ends_with(suffix))
                .unwrap_or(true)
        }) {
            return false;
        }
        if self
            .message_contains
            .as_ref()
            .is_some_and(|message| !actual.message.contains(message))
        {
            return false;
        }
        true
    }

    fn describe(&self) -> String {
        let mut parts = vec![self.id.clone()];
        if let Some(severity) = self.severity {
            parts.push(severity.as_str().to_string());
        }
        if let Some(file_suffix) = &self.file_suffix {
            parts.push(file_suffix.clone());
        }
        if let Some(line) = self.line {
            parts.push(format!("line {line}"));
        }
        if let Some(message) = &self.message_contains {
            parts.push(format!("message contains `{message}`"));
        }
        parts.join(" ")
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedSummary {
    suppressed: Option<usize>,
    baseline_ignored: Option<usize>,
    baseline_stale: Option<usize>,
}

fn actual_diagnostics(diagnostics: &[Diagnostic], fixture_root: &Utf8Path) -> String {
    if diagnostics.is_empty() {
        return "  (none)".to_string();
    }

    diagnostics
        .iter()
        .map(|diagnostic| diagnostic_summary(diagnostic, fixture_root))
        .collect::<Vec<_>>()
        .join("\n")
}

fn diagnostic_summary(diagnostic: &Diagnostic, fixture_root: &Utf8Path) -> String {
    let span = diagnostic
        .span
        .as_ref()
        .map(|span| {
            format!(
                "{}:{}",
                normalized_file(&span.file, fixture_root),
                span.line
            )
        })
        .unwrap_or_else(|| "<workspace>".to_string());
    format!(
        "  - {} {} {} :: {}",
        diagnostic.id,
        diagnostic.severity.as_str(),
        span,
        diagnostic.message
    )
}

fn expected_diagnostics(expectations: &[ExpectedDiagnostic]) -> String {
    if expectations.is_empty() {
        return "  (none)".to_string();
    }

    expectations
        .iter()
        .map(|expectation| format!("  - {}", expectation.describe()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn normalized_file(file: &Utf8Path, fixture_root: &Utf8Path) -> String {
    if file.is_absolute() {
        file.strip_prefix(fixture_root)
            .map(Utf8Path::to_string)
            .unwrap_or_else(|_| file.to_string())
    } else {
        file.to_string()
    }
}

fn utf8_path(path: &Path) -> Result<Utf8PathBuf, Box<dyn std::error::Error>> {
    Utf8PathBuf::from_path_buf(path.to_path_buf())
        .map_err(|path| failure(format!("path is not UTF-8: {}", path.display())))
}

fn failure(message: String) -> Box<dyn std::error::Error> {
    message.into()
}
