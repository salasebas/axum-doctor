#![cfg(feature = "unstable-api")]

mod support;

use std::error::Error;
use std::fs;

use axum_doctor::unstable::{build_project_snapshot, ProjectSnapshot};
use axum_doctor::{run_check, Profile, ScanOptions};
use camino::Utf8PathBuf;

type TestResult = Result<(), Box<dyn Error>>;

const SERVICE: (&str, &str) = (
    "Cargo.toml",
    "[package]\nname = \"service\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\naxum = \"0.8\"\n",
);

const ITEMS: (&str, &str) = (
    "src/items.rs",
    r#"use axum::{routing::post, Router};
    async fn create() {}
    pub fn router() -> Router { Router::new().route("/new", post(create)) }"#,
);

#[test]
fn a_router_in_another_file_keeps_its_prefix_and_layers() -> TestResult {
    for (call, factory) in [
        ("items::router()", "router()"),
        ("items::router(state.clone())", "router(state: State)"),
        ("crate::items::router()", "router()"),
    ] {
        let items = ITEMS.1.replace("router()", factory);
        let app = format!(
            r#"mod items;
            use axum::Router;
            pub fn app(state: State) -> Router {{
                Router::new()
                    .nest("/items", {call})
                    .layer(auth_layer())
                    .merge({call})
            }}"#
        );
        let snapshot = snapshot_of(&[SERVICE, ("src/lib.rs", &app), (ITEMS.0, &items)])?;
        assert_eq!(
            layers(&snapshot),
            ["/items/new [auth_layer()]", "/new []"],
            "{call}"
        );
        assert!(
            snapshot.route_index.unresolved_references.is_empty(),
            "{call}"
        );
    }
    Ok(())
}

#[test]
fn calls_that_cannot_be_followed_stay_unresolved() -> TestResult {
    let snapshot = snapshot_of(&[
        SERVICE,
        (
            "src/lib.rs",
            r#"mod items;
            use axum::Router;
            pub fn app() -> Router {
                Router::new()
                    .merge(items::missing())
                    .merge(items::with_layer(Router::new()))
                    .merge(items::looped())
                    .merge(items::first())
            }"#,
        ),
        (
            "src/items.rs",
            r#"use axum::{routing::get, Router};
            pub fn with_layer(router: Router) -> Router { router.layer(auth_layer()) }
            pub fn looped() -> Router {
                let mut router = Router::new().route("/known", get(show));
                for name in NAMES { router = router.route(name, get(show)); }
                router
            }
            pub fn first() -> Router { Router::new().merge(second()) }
            pub fn second() -> Router { Router::new().merge(first()) }"#,
        ),
    ])?;
    let references = snapshot
        .route_index
        .unresolved_references
        .iter()
        .map(|call| call.reference.as_str())
        .collect::<Vec<_>>();
    assert_eq!(layers(&snapshot), ["/known []"]);
    assert_eq!(
        references,
        [
            "name",
            "first()",
            "items::missing()",
            "items::with_layer(Router::new())",
        ]
    );
    Ok(())
}

#[test]
fn a_module_shared_by_two_targets_lists_each_route_once() -> TestResult {
    let app = r#"use axum::Router;
        mod items;
        pub fn app() -> Router { Router::new().nest("/items", items::router()) }"#;
    let snapshot = snapshot_of(&[SERVICE, ("src/lib.rs", app), ("src/main.rs", app), ITEMS])?;
    assert_eq!(layers(&snapshot), ["/items/new []"]);
    Ok(())
}

#[test]
fn clones_are_separate_only_when_they_differ() -> TestResult {
    for (case, body, expected) in [
        (
            "layered clone",
            "let private = public.clone().layer(auth()); (public, private)",
            &["/x [auth()]", "/x []"][..],
        ),
        (
            "layer added to the clone later",
            "let mut private = public.clone(); private = private.layer(auth()); (public, private)",
            &["/x [auth()]", "/x []"],
        ),
        (
            "layered original",
            "let open = public.clone(); let private = public.layer(auth()); (open, private)",
            &["/x []", "/x [auth()]"],
        ),
        (
            "clone with another route",
            r#"let more = public.clone().route("/y", get(show)); (public, more)"#,
            &["/x []", "/y []", "/x []"],
        ),
        (
            "plain clone",
            "let copy = public.clone(); (public, copy)",
            &["/x []"],
        ),
        (
            "layered clone joined to another router",
            "let app = Router::new().merge(public.clone().layer(auth())); (public, app)",
            &["/x [auth()]", "/x []"],
        ),
        (
            "original used only through clones",
            r#"Router::new().nest("/a", public.clone()).nest("/b", public.clone())"#,
            &["/a/x []", "/b/x []"],
        ),
        (
            "clone passed to unknown code",
            "serve(public.clone())",
            &["/x []"],
        ),
        (
            "original extended after its clone",
            r#"Router::new().nest("/a", public.clone()); let public = public.route("/y", get(show));"#,
            &["/x []", "/y []"],
        ),
    ] {
        let source = format!(
            r#"use axum::{{routing::get, Router}};
            pub fn app() {{
                let public = Router::new().route("/x", get(show));
                {body}
            }}"#
        );
        let snapshot = snapshot_of(&[SERVICE, ("src/lib.rs", &source)])?;
        assert_eq!(layers(&snapshot), expected, "{case}");
    }
    Ok(())
}

const WORKSPACE: [(&str, &str); 3] = [
    (
        "Cargo.toml",
        "[workspace]\nmembers = [\"api\", \"server\"]\nresolver = \"2\"\n",
    ),
    (
        "api/Cargo.toml",
        "[package]\nname = \"api\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\naxum = \"0.8\"\n",
    ),
    (
        "server/Cargo.toml",
        "[package]\nname = \"server\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\naxum = \"0.8\"\napi = { path = \"../api\" }\n",
    ),
];

#[test]
fn a_router_from_a_workspace_crate_reports_from_its_own_package() -> TestResult {
    let api = r#"use axum::{routing::{get, post}, Router};
        pub fn router() -> Router {
            Router::new()
                .route("/new", post(create))
                .layer(auth_layer())
                .route("/health", get(show))
                .route("/ready", get(show))
                .fallback(show)
        }"#;
    let server = r#"use axum::{routing::get, Router};
        fn main() { serve(Router::new().route("/", get(show)).merge(api::router())); }
        fn app() -> Router { Router::new().route("/", get(show)).merge(api::router()) }"#;
    let files = [
        WORKSPACE.as_slice(),
        &[("api/src/lib.rs", api), ("server/src/main.rs", server)],
    ]
    .concat();

    let snapshot = snapshot_of(&files)?;
    assert_eq!(
        layers(&snapshot),
        ["/ []", "/new [auth_layer()]", "/health []", "/ready []"]
    );
    assert!(snapshot.route_index.unresolved_references.is_empty());

    let (_temp, options) = project(&files)?;
    let findings = run_check(&options)?
        .diagnostics
        .into_iter()
        .filter(|finding| {
            ["AXD2001", "AXD2006", "AXD2007", "AXD2010", "AXD9001"].contains(&finding.id.as_str())
        })
        .map(|finding| (finding.id, finding.package))
        .collect::<Vec<_>>();
    assert_eq!(findings, [("AXD2010".to_owned(), Some("api".to_owned()))]);
    Ok(())
}

fn project(files: &[(&str, &str)]) -> Result<(tempfile::TempDir, ScanOptions), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    for (path, source) in files {
        let path = temp.path().join(path);
        fs::create_dir_all(path.parent().ok_or("missing parent directory")?)?;
        fs::write(path, source)?;
    }
    support::enable_rules(
        temp.path(),
        &["AXD2001", "AXD2006", "AXD2007", "AXD2010", "AXD9001"],
    )?;
    let manifest = Utf8PathBuf::from_path_buf(temp.path().join("Cargo.toml"))
        .map_err(|path| format!("path is not UTF-8: {}", path.display()))?;
    Ok((
        temp,
        ScanOptions {
            manifest_path: Some(manifest),
            workspace: true,
            profile: Some(Profile::Prod),
            ..ScanOptions::default()
        },
    ))
}

fn snapshot_of(files: &[(&str, &str)]) -> Result<ProjectSnapshot, Box<dyn Error>> {
    let (_temp, options) = project(files)?;
    Ok(build_project_snapshot(&options)?.0)
}

fn layers(snapshot: &ProjectSnapshot) -> Vec<String> {
    snapshot
        .route_index
        .routes
        .iter()
        .map(|route| format!("{} [{}]", route.path, route.router_layers.join(" ")))
        .collect()
}
