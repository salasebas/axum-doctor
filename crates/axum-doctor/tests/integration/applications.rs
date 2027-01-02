use std::error::Error;
use std::fs;

use axum_doctor::{run_check, ScanOptions};
use camino::Utf8PathBuf;

use crate::support::lockfile::lock_dependencies;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const ROOT: &str = "[package]\nname = 'shop'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n";
const DOCKERFILE: (&str, &str) = ("Dockerfile", "RUN cargo build --release\n");

fn findings(rule: &str, detect: &str, files: &[(&str, &str)]) -> TestResult<Vec<String>> {
    let temp = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    let config = format!("[detect]\n{detect}\n[rules]\n{rule} = 'warn'\n");
    let defaults = [("Cargo.toml", ROOT), ("axum-doctor.toml", config.as_str())];
    for (path, text) in defaults.iter().chain(files) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().ok_or("file without a parent")?)?;
        fs::write(path, text)?;
    }
    lock_dependencies(root.as_std_path())?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        ..ScanOptions::default()
    })?;
    Ok(report
        .diagnostics
        .into_iter()
        .filter(|finding| finding.id == rule)
        .filter_map(|finding| finding.span)
        .map(|span| format!("{}:{}", span.file, span.line))
        .collect())
}

#[test]
fn only_servers_awaited_by_a_binary_are_checked() -> TestResult {
    let server = "pub async fn start() {\naxum::serve(l, app()).await;\n}\n\
        fn app() -> axum::Router { axum::Router::new().route(\"/\", get(x)) }";
    for (name, main, detect, reported) in [
        (
            "awaited",
            "async fn main() { shop::start().await }",
            "",
            true,
        ),
        ("no binary", "fn helper() { shop::start() }", "", false),
        (
            "spawned",
            "async fn main() { tokio::spawn(shop::start()); stop().await }",
            "",
            false,
        ),
        (
            "spawned in a block",
            "async fn main() { tasks.spawn(async { shop::start().await }); }",
            "",
            false,
        ),
        (
            "dropped",
            "async fn main() { drop(shop::start()) }",
            "",
            false,
        ),
        (
            "discarded",
            "async fn main() { let _ = shop::start(); }",
            "",
            false,
        ),
        (
            "dropped in a block",
            "async fn main() { drop(async { shop::start().await }) }",
            "",
            false,
        ),
        (
            "spawned from a variable",
            "async fn main() { let server = shop::start(); tokio::spawn(server).await; }",
            "",
            false,
        ),
        (
            "awaited later",
            "async fn main() { let server = shop::start(); ready(); server.await }",
            "",
            true,
        ),
        (
            "only referenced",
            "fn main() { let _start = shop::start; }",
            "",
            false,
        ),
        (
            "pinned and raced",
            "async fn main() { let server = shop::start(); tokio::pin!(server);\n\
             tokio::select! { _ = &mut server => {}, _ = stop() => {} } }",
            "",
            true,
        ),
        (
            "joined",
            "async fn main() { let server = shop::start(); tokio::join!(server, work()); }",
            "",
            true,
        ),
        (
            "wrapped",
            "async fn main() { timeout(LIMIT, Box::pin(shop::start())).await }",
            "",
            true,
        ),
        (
            "polled by a helper",
            "async fn main() { run(shop::start()).await }\n\
             async fn run(server: impl Future) { server.await }",
            "",
            true,
        ),
        (
            "dropped by a helper",
            "async fn main() { run(shop::start()).await }\n\
             async fn run(server: impl Future) { drop(server) }",
            "",
            false,
        ),
        (
            "blocked on",
            "fn main() { Runtime::new().unwrap().block_on(async { shop::start().await }) }",
            "",
            true,
        ),
        (
            "raced against a signal",
            "async fn main() { tokio::select! { _ = shop::start() => {}, _ = stop() => {} } }",
            "",
            true,
        ),
        (
            "internal",
            "async fn main() { shop::start().await }",
            "internal_listeners = ['start']",
            false,
        ),
    ] {
        let actual = findings(
            "AXD2006",
            detect,
            &[DOCKERFILE, ("src/lib.rs", server), ("src/main.rs", main)],
        )?;
        let expected = reported.then(|| "src/lib.rs:4".to_owned());
        assert_eq!(actual, Vec::from_iter(expected), "{name}");
    }
    Ok(())
}

#[test]
fn a_server_future_must_be_polled() -> TestResult {
    for (name, body, reported) in [
        ("awaited", "axum::serve(l, app).await;", true),
        ("full path", "axum::serve::serve(l, app).await;", true),
        (
            "module import",
            "use axum::serve; serve::serve(l, app).await;",
            true,
        ),
        (
            "graceful shutdown",
            "axum::serve(l, app).with_graceful_shutdown(stop()).await.unwrap();",
            true,
        ),
        (
            "awaited later",
            "let s = axum::serve(l, app); s.await;",
            true,
        ),
        ("returned by a helper", "helper(app).await;", true),
        ("dropped helper", "drop(helper(app));", false),
        ("async helper", "wait(app).await;", true),
        ("dropped async helper", "drop(wait(app));", false),
        ("dropped", "drop(axum::serve(l, app));", false),
        (
            "dropped after its block",
            "let s = async { axum::serve(l, app) }.await; drop(s);",
            false,
        ),
        (
            "dropped after a tuple",
            "let s = async { (axum::serve(l, app), 1) }.await; drop(s);",
            false,
        ),
        (
            "awaited after its block",
            "let s = async { axum::serve(l, app) }.await; s.await;",
            true,
        ),
        (
            "awaited after a deadline",
            "timeout(LIMIT, async { axum::serve(l, app) }).await.unwrap().await;",
            true,
        ),
        ("never used", "let s = axum::serve(l, app);", false),
    ] {
        let main = format!(
            "use axum::{{routing::get, Router}};\nasync fn main() {{\n\
             let app = Router::new().route(\"/\", get(x));\n{body}\n}}\n\
             fn helper(app: Router) -> Serve {{ axum::serve(l, app) }}\n\
             async fn wait(app: Router) {{ axum::serve(l, app).await }}"
        );
        let actual = findings("AXD2006", "", &[DOCKERFILE, ("src/main.rs", &main)])?;
        assert_eq!(actual.len(), usize::from(reported), "{name}: {actual:?}");
    }
    Ok(())
}

#[test]
fn binaries_that_share_a_server_report_it_once() -> TestResult {
    let server = "pub async fn start() {\naxum::serve(l, app()).await;\n}\n\
        fn app() -> axum::Router { axum::Router::new().route(\"/\", get(x)) }";
    let main = "async fn main() { shop::start().await }";
    let actual = findings(
        "AXD2006",
        "",
        &[
            DOCKERFILE,
            ("src/lib.rs", server),
            ("src/main.rs", main),
            ("src/bin/worker.rs", main),
        ],
    )?;
    assert_eq!(actual, ["src/lib.rs:4"]);
    Ok(())
}

#[test]
fn a_binary_package_without_axum_serves_only_what_it_runs() -> TestResult {
    for (name, main, reported) in [
        ("awaited", "async fn main() { server::start().await }", true),
        (
            "imported",
            "use server::start as run;\nfn main() { runtime.block_on(run()) }",
            true,
        ),
        ("sync", "fn main() { server::start_blocking() }", true),
        ("never called", "fn main() {}\nasync fn unused() { server::start().await }", false),
        ("run by a local function", "async fn main() { run().await }\nasync fn run() { server::start().await }", true),
        ("local future dropped", "async fn main() { drop(run()) }\nasync fn run() { server::start().await }", false),
        ("import of another function", "async fn main() { start().await }\nasync fn start() {}\nfn other() { use server::start; }", false),
        (
            "shared types",
            "fn main() { server::Config::load(); }",
            false,
        ),
        ("dropped", "fn main() { drop(server::start()) }", false),
        (
            "spawned",
            "async fn main() { tokio::spawn(async { server::start().await }); }",
            false,
        ),
        (
            "spawned in a set",
            "async fn main() { tasks.spawn(async { server::start().await }); }",
            false,
        ),
        (
            "test",
            "fn main() {}\n#[cfg(test)] mod t { async fn x() { server::start().await } }",
            false,
        ),
    ] {
        let actual = findings(
            "AXD2006",
            "",
            &[
                DOCKERFILE,
                (
                    "Cargo.toml",
                    "[package]\nname = 'shop'\nversion = '0.1.0'\n\
                     [dependencies]\nserver = { path = 'server' }\n\
                     [workspace]\nmembers = ['server']\n",
                ),
                (
                    "server/Cargo.toml",
                    "[package]\nname = 'server'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n",
                ),
                (
                    "server/src/lib.rs",
                    "pub async fn start() { axum::serve(l, axum::Router::new().route(\"/\", get(x))).await; }\n\
                     pub fn start_blocking() { runtime().block_on(start()) }",
                ),
                ("src/main.rs", main),
            ],
        )?;
        let expected = reported.then(|| "server/src/lib.rs:1".to_owned());
        assert_eq!(actual, Vec::from_iter(expected), "{name}");
    }
    Ok(())
}

#[test]
fn a_health_endpoint_is_expected_only_in_containers_without_a_probe() -> TestResult {
    let main = |routes: &str| {
        format!(
            "use axum::{{routing::get, Router}};\nasync fn main() {{\n\
             axum::serve(l, Router::new().route(\"/items\", get(list)){routes}).await;\n}}"
        )
    };
    let deployment = |probe: &str| {
        format!("apiVersion: apps/v1\nkind: Deployment\nspec:\n  image: shop\n  {probe}\n")
    };
    let (plain, probed) = (deployment(""), deployment("livenessProbe: {}"));
    for (name, routes, file, reported) in [
        ("no container", "", None, false),
        ("Dockerfile", "", Some(DOCKERFILE), true),
        (
            "Dockerfile with a probe",
            "",
            Some((
                "Dockerfile",
                "RUN cargo build\nHEALTHCHECK CMD nc -z localhost 80\n",
            )),
            false,
        ),
        (
            "compose file for the app",
            "",
            Some((
                "compose.yaml",
                "services:\n  web:\n    image: acme/shop:1\n",
            )),
            true,
        ),
        (
            "compose file for a database",
            "",
            Some((
                "docker-compose.yml",
                "services:\n  db:\n    image: postgres\n",
            )),
            false,
        ),
        ("manifest", "", Some(("k8s/app.yaml", plain.as_str())), true),
        (
            "manifest with a probe",
            "",
            Some(("k8s/app.yaml", probed.as_str())),
            false,
        ),
        (
            "nested health path",
            ".nest(\"/api\", Router::new().route(\"/v1/healthcheck\", get(ok)))",
            Some(DOCKERFILE),
            false,
        ),
        (
            "ping",
            ".route(\"/ping\", get(ok))",
            Some(DOCKERFILE),
            false,
        ),
        (
            "configured path",
            ".route(\"/probe\", get(ok))",
            Some(DOCKERFILE),
            false,
        ),
        (
            "status of an order",
            ".route(\"/orders/{id}/status\", get(ok))",
            Some(DOCKERFILE),
            true,
        ),
        (
            "path the scan cannot read",
            ".route(PROBE, get(ok))",
            Some(DOCKERFILE),
            false,
        ),
        (
            "health path under a prefix the scan cannot read",
            ".nest(PREFIX, Router::new().route(\"/health\", get(ok)))",
            Some(DOCKERFILE),
            false,
        ),
        (
            "router the scan cannot follow",
            ".merge(sdk::routes())",
            Some(DOCKERFILE),
            false,
        ),
    ] {
        let main = main(routes);
        let mut files = vec![("src/main.rs", main.as_str())];
        files.extend(file);
        let actual = findings("AXD2006", "health_paths = ['/probe']", &files)?;
        assert_eq!(actual.len(), usize::from(reported), "{name}: {actual:?}");
    }
    Ok(())
}

#[test]
fn a_health_finding_names_the_container_file_with_forward_slashes() -> TestResult {
    let found = crate::support::findings(
        &[
            (
                "src/main.rs",
                "async fn main() { axum::serve(l, Router::new().route(\"/items\", get(list))).await; }",
            ),
            (
                "k8s/app.yaml",
                "apiVersion: apps/v1\nkind: Deployment\nspec:\n  image: app\n",
            ),
        ],
        "AXD2006",
        "",
    )?;
    let evidence = found.iter().flat_map(|finding| &finding.evidence);
    assert_eq!(
        evidence.map(|item| item.value.as_str()).collect::<Vec<_>>(),
        ["k8s/app.yaml"]
    );
    Ok(())
}
