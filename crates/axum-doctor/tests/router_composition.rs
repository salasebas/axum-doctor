#![cfg(feature = "unstable-api")]

#[path = "support/stubs.rs"]
mod stubs;
mod support;

use std::error::Error;
use std::fs;

use axum_doctor::unstable::{build_project_snapshot, ProjectSnapshot, RouteInfo};
use axum_doctor::{run_check, Profile, ScanOptions};
use camino::Utf8PathBuf;
use stubs::stub_dependencies;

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
                    .merge(items::early(flag))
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
            pub fn early(flag: bool) -> Router {
                let mut router = Router::new().route("/late", get(show));
                if flag { return Router::new().route("/early", get(show)); }
                if flag { router = router.typed_get(show); }
                let router = {
                    if flag { return alternate(); }
                    if flag { router = router.merge(other()); }
                    router
                };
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
    assert_eq!(layers(&snapshot), ["/known []", "/late []"]);
    assert_eq!(
        references,
        [
            "name",
            "first()",
            "typed_get(show)",
            "other()",
            r#"Router::new().route("/early", get(show))"#,
            "alternate()",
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
    let cases = [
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
            "unused plain clone",
            r#"let copy = public.clone(); Router::new().nest("/a", public).layer(auth())"#,
            &["/a/x [auth()]"],
        ),
        (
            "unused clone of an unused original",
            "let _backup = public.clone();",
            &["/x []"],
        ),
        (
            "unused clone beside a mounted clone",
            r#"let _backup = public.clone(); Router::new().nest("/a", public.clone())"#,
            &["/a/x []"],
        ),
        (
            "unused clone from before a new layer",
            r#"let _backup = public.clone(); let public = public.layer(auth());
            Router::new().nest("/a", public.clone())"#,
            &["/a/x [auth()]"],
        ),
        (
            "unused clone of a clone",
            r#"let copy = public.clone(); let _backup = copy.clone();
            Router::new().nest("/a", public.clone())"#,
            &["/a/x []"],
        ),
        (
            "state with the name of the router",
            r#"let api = Router::new().route("/y", get(show)).with_state(api);
            Router::new().nest("/a", api.clone()).merge(public)"#,
            &["/a/y []", "/x []"],
        ),
        (
            "original also cloned in test code",
            r#"#[cfg(test)] let copy = public.clone(); Router::new().nest("/a", public.clone())"#,
            &["/a/x []"],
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
    ];
    let snapshot = snapshot_of_crates(cases.iter().map(|(_, body, _)| {
        format!(
            r#"use axum::{{routing::get, Router}};
            pub fn app() {{
                let public = Router::new().route("/x", get(show));
                {body}
            }}"#
        )
    }))?;
    for (index, (case, _, expected)) in cases.into_iter().enumerate() {
        assert_eq!(layers_in(&snapshot, &crate_root(index)), expected, "{case}");
    }
    Ok(())
}

#[test]
fn served_routers_keep_the_routes_and_layers_written_inline() -> TestResult {
    let secured = r#"Router::new().nest("/items", items()).layer(auth())"#;
    let bound = format!("let app = {secured}; axum::serve(listener, app).await.unwrap();");
    let expected = &["/items/new [auth()]"][..];
    let cases = [
        (bound, expected),
        (format!("axum::serve(listener, {secured}).await.unwrap();"), expected),
        (format!("axum::serve(listener, {secured}).await?; Ok(())"), expected),
        (format!("axum::serve(listener, {secured}.into_make_service()).await"), expected),
        (
            format!("use axum::serve as run; run(listener, {secured}).with_graceful_shutdown(stop()).await"),
            expected,
        ),
        (format!("let server = axum::serve(listener, {secured}); server.await"), expected),
        (
            format!("tokio::spawn(async move {{ axum::serve(listener, {secured}).await }});"),
            expected,
        ),
        (
            format!("tokio::select! {{ _ = axum::serve(listener, {secured}) => {{}} }}"),
            expected,
        ),
        (
            r#"axum::serve(listener, Router::new().route("/direct", get(show)).layer(auth())).await"#.into(),
            &["/new []", "/direct [auth()]"],
        ),
        (
            "let app = items(); axum::serve(listener, app.layer(auth())).await".into(),
            &["/new [auth()]"],
        ),
        (
            r#"let app = items(); axum::serve(listener, app.nest("/more", Router::new().route("/x", get(show)))).await"#.into(),
            &["/new []", "/more/x []"],
        ),
        (
            "let app = items(); if open { axum::serve(a, app).await } else { axum::serve(b, app.layer(auth())).await }".into(),
            &["/new []", "/new [auth()]"],
        ),
        (
            "let app = items(); if open { axum::serve(a, app.layer(auth())).await } else { axum::serve(b, app).await }".into(),
            &["/new [auth()]", "/new []"],
        ),
        (
            "let app = items(); if open { axum::serve(a, app.layer(auth())).await } else { unknown(app).await }".into(),
            &["/new []", "/new [auth()]"],
        ),
        (
            "let app = items(); if open { let app = other(); axum::serve(listener, app.layer(auth())).await }".into(),
            &["/new []"],
        ),
        (
            "let app = items(); if let Some(app) = other() { axum::serve(a, app.layer(auth())).await } else { axum::serve(b, app).await }".into(),
            &["/new []"],
        ),
        (
            "let app = items(); { axum::serve(listener, app.layer(auth())).await; cleanup() }".into(),
            &["/new [auth()]"],
        ),
        (
            r#"let app = items(); if open { axum::serve(a, app).await } else { axum::serve(b, Router::new().nest("/api", app)).await }"#.into(),
            &["/new []", "/api/new []"],
        ),
        (format!("unknown(listener, {secured});"), &["/new []"]),
        (
            format!("fn serve(a: A, b: B) {{}} serve(listener, {secured});"),
            &["/new []"],
        ),
    ];
    let snapshot = snapshot_of_crates(cases.iter().map(|(body, _)| {
        format!(
            r#"use axum::{{routing::{{get, post}}, Router}};
            fn items() -> Router {{ Router::new().route("/new", post(create)) }}
            async fn run() {{ {body} }}"#
        )
    }))?;
    for (index, (body, expected)) in cases.into_iter().enumerate() {
        assert_eq!(layers_in(&snapshot, &crate_root(index)), expected, "{body}");
    }
    let unresolved = &snapshot.route_index.unresolved_references;
    assert!(unresolved.is_empty(), "{unresolved:?}");
    Ok(())
}

#[test]
fn routers_bound_in_nested_blocks_match_the_function_level() -> TestResult {
    let secured = r#"let app = Router::new().nest("/items", items()).layer(auth());"#;
    let served = format!("{secured} axum::serve(listener, app).await.unwrap();");
    let protected = &["/items/new [auth()]"][..];
    let cases = [
        (format!("tokio::spawn(async move {{ {served} }}).await;"), protected),
        (format!("if tls {{ {served} }}"), protected),
        (format!("match mode {{ Mode::Http => {{ {served} }} _ => {{}} }}"), protected),
        (format!("loop {{ {{ {served} }} }}"), protected),
        (format!("tokio::select! {{ _ = async {{ {served} }} => {{}} }}"), protected),
        (format!("tokio::spawn(async move {{ {secured} unknown(app).await }});"), protected),
        (
            "tokio::spawn(async move { let app = items(); let app = app.layer(auth()); axum::serve(listener, app).await });".into(),
            &["/new [auth()]"],
        ),
        (
            "tokio::spawn(async move { let mut app = items(); app = app.layer(auth()); axum::serve(listener, app).await });".into(),
            &["/new [auth()]"],
        ),
        (
            r#"let app = { let api = items(); Router::new().nest("/api", api) }; axum::serve(listener, app.layer(auth())).await"#.into(),
            &["/api/new [auth()]"],
        ),
        (
            r#"let app = if open { let api = items(); Router::new().nest("/api", api).layer(auth()) } else { other() };"#.into(),
            &["/api/new [auth()]"],
        ),
        (
            "let app = items(); tokio::spawn(async move { let app = app.layer(auth()); axum::serve(listener, app).await });".into(),
            &["/new [auth()]"],
        ),
        (
            "let unused = { let inner = items(); inner.clone() };".into(),
            &["/new []"],
        ),
        (
            r#"unknown({ let _other = items(); Router::new().route("/inline", get(show)) });"#.into(),
            &["/new []"],
        ),
        (
            r#"let app = items(); { let app = Router::new().with_state({ axum::serve(a, app.layer(auth())).await; }); }"#.into(),
            &["/new [auth()]"],
        ),
        (
            r#"tokio::join!(async { #[cfg(test)] let app = Router::new().route("/test", get(show)); })"#.into(),
            &["/new []"],
        ),
        (
            "let app = items(); if let Some(app) = wrap(app.layer(auth())) { unknown(app) }".into(),
            &["/new []"],
        ),
        (
            "let app = items(); for listener in listeners { let app = app.clone(); tokio::spawn(async move { axum::serve(listener, app).await }); }".into(),
            &["/new []"],
        ),
        (
            "let app = items(); if open { let app = app.layer(auth()); unknown(app) } else { unknown(app) }".into(),
            &["/new [auth()]", "/new []"],
        ),
        (
            "let app = items(); if open { let app = app.layer(auth()); unknown(app) } else { let app = app.layer(admin()); unknown(app) }".into(),
            &["/new [auth()]", "/new [admin()]"],
        ),
        (
            r#"let app = items(); if open { let app = Router::new().route("/inner", get(show)); axum::serve(a, app).await; } axum::serve(b, app.layer(auth())).await"#.into(),
            &["/inner []", "/new [auth()]"],
        ),
        (
            r#"let app = items(); tokio::join!(async { let app = Router::new().route("/inner", get(show)); axum::serve(a, app).await }, axum::serve(b, app.layer(auth())));"#.into(),
            &["/inner []", "/new [auth()]"],
        ),
        (
            r#"let app = items(); if open { let app = other(); app.route("/lost", get(show)); } axum::serve(b, app).await"#.into(),
            &["/new []"],
        ),
        (
            "tokio::spawn(async move { unknown(Router::new().nest(\"/items\", items())).await });".into(),
            &["/new []"],
        ),
    ];
    let sources = cases
        .iter()
        .enumerate()
        .map(|(index, (body, _))| {
            (
                format!("src/case_{index}.rs"),
                format!(
                    r#"use axum::{{routing::{{get, post}}, Router}};
                    fn items() -> Router {{ Router::new().route("/new", post(create)) }}
                    async fn run() {{ {body} }}"#
                ),
            )
        })
        .collect::<Vec<_>>();
    let modules = (0..cases.len())
        .map(|index| format!("mod case_{index};\n"))
        .collect::<String>();
    let mut files = vec![SERVICE, ("src/lib.rs", modules.as_str())];
    files.extend(
        sources
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str())),
    );
    let snapshot = snapshot_of(&files)?;
    for ((body, expected), (path, _)) in cases.iter().zip(&sources) {
        let routes = snapshot
            .route_index
            .routes
            .iter()
            .filter(|route| route.span.file.as_str() == path)
            .map(described)
            .collect::<Vec<_>>();
        assert_eq!(routes, *expected, "{body}");
    }
    assert!(snapshot.route_index.unresolved_references.is_empty());
    Ok(())
}

#[test]
fn a_nested_router_added_to_an_outer_one_is_not_listed_on_its_own() -> TestResult {
    let snapshot = snapshot_of(&[
        SERVICE,
        (
            "src/lib.rs",
            r#"use axum::{routing::post, Router};
            pub fn app(debug: bool) -> Router {
                let layer = Router::new();
                let mut app = Router::new().route("/known", post(create));
                if debug {
                    let extra = Router::new().route("/debug", post(create));
                    app = app.merge(extra.layer(trace()));
                }
                if debug {
                    app = app.merge({ let more = Router::new().route("/more", post(create)); more });
                    let braced = Router::new().route("/braced", post(create));
                    app = app.merge({ braced });
                    app = app.nest("/mixed", { let mixed = Router::new().route("/mixed", post(create)); mixed.merge(layer) });
                }
                app.layer(auth())
            }"#,
        ),
    ])?;
    assert_eq!(layers(&snapshot), ["/known [auth()]"]);
    assert_eq!(
        snapshot.route_index.unresolved_references[0].reference,
        "extra.layer(trace())"
    );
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

#[test]
fn servers_sharing_a_crate_are_checked_separately() -> TestResult {
    let api = r#"use axum::{routing::get, Router};
        fn probes() -> Router {
            Router::new().route("/health", get(show)).route("/ready", get(show))
        }
        pub fn router() -> Router { Router::new().route("/items", get(show)).merge(probes()) }"#;
    let healthy = r#"use axum::{routing::get, Router};
        fn app() -> Router {
            Router::new()
                .merge(api::router())
                .fallback(show)
        }"#;
    let bare = r#"use axum::{routing::get, Router};
        fn app() -> Router { Router::new().route("/", get(show)).nest("/api", api::router()) }"#;
    let bare_manifest = WORKSPACE[2].1.replace("\"server\"", "\"bare\"");
    let (_temp, options) = project(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"api\", \"server\", \"bare\"]\nresolver = \"2\"\n",
        ),
        WORKSPACE[1],
        WORKSPACE[2],
        ("bare/Cargo.toml", &bare_manifest),
        ("api/src/lib.rs", api),
        ("server/src/main.rs", healthy),
        ("bare/src/main.rs", bare),
    ])?;
    let mut findings = run_check(&options)?
        .diagnostics
        .into_iter()
        .filter(|finding| ["AXD2001", "AXD2006", "AXD2007"].contains(&finding.id.as_str()))
        .map(|finding| (finding.id, finding.package.unwrap_or_default()))
        .collect::<Vec<_>>();
    findings.sort();
    assert_eq!(
        findings,
        ["AXD2001", "AXD2006", "AXD2007"].map(|id| (id.to_owned(), "bare".to_owned()))
    );
    Ok(())
}

fn project(files: &[(&str, &str)]) -> Result<(tempfile::TempDir, ScanOptions), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    for (path, source) in files {
        let path = temp.path().join(path);
        fs::create_dir_all(path.parent().ok_or("missing parent directory")?)?;
        fs::write(path, source)?;
    }
    stub_dependencies(temp.path())?;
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

/// Builds one workspace in which each source is the root of its own crate.
fn snapshot_of_crates(
    sources: impl Iterator<Item = String>,
) -> Result<ProjectSnapshot, Box<dyn Error>> {
    let mut members = Vec::new();
    let mut files = Vec::new();
    for (index, source) in sources.enumerate() {
        let member = format!("case_{index}");
        let manifest = SERVICE.1.replace("\"service\"", &format!("\"{member}\""));
        files.push((format!("{member}/Cargo.toml"), manifest));
        files.push((crate_root(index), source));
        members.push(member);
    }
    files.push((
        "Cargo.toml".to_owned(),
        format!("[workspace]\nmembers = {members:?}\nresolver = \"2\"\n"),
    ));
    let files = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    snapshot_of(&files)
}

fn crate_root(index: usize) -> String {
    format!("case_{index}/src/lib.rs")
}

fn layers(snapshot: &ProjectSnapshot) -> Vec<String> {
    layers_in(snapshot, "")
}

fn layers_in(snapshot: &ProjectSnapshot, prefix: &str) -> Vec<String> {
    snapshot
        .route_index
        .routes
        .iter()
        .filter(|route| route.span.file.as_str().starts_with(prefix))
        .map(described)
        .collect()
}

fn described(route: &RouteInfo) -> String {
    format!("{} [{}]", route.path, route.router_layers.join(" "))
}
