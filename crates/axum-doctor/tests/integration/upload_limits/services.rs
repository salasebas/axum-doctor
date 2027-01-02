use crate::support::findings;

use super::Result;

const IMPORTS: &str =
    "use axum::{extract::{DefaultBodyLimit, Multipart}, routing::{get, post}, Router};
use tower::{Layer, ServiceBuilder};
";
const UPLOAD: &str = "
async fn upload(mut form: Multipart) {
    form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?;
}";

fn reported(source: &str) -> Result<usize> {
    let source = format!("{IMPORTS}{source}{UPLOAD}");
    Ok(findings(&[("src/main.rs", &source)], "AXD3009", "")?.len())
}

#[test]
fn layers_apply_to_the_service_they_wrap() -> Result<()> {
    for (name, source, expected) in [
        (
            "service builder around the router",
            r#"async fn main() {
                let app = Router::new().route("/", post(upload));
                let app = ServiceBuilder::new().layer(DefaultBodyLimit::disable()).service(app);
                axum::serve(l, app).await;
            }"#,
            0,
        ),
        (
            "layer called on the router",
            r#"async fn main() {
                let app = Router::new().route("/", post(upload));
                axum::serve(l, DefaultBodyLimit::disable().layer(app).into_make_service()).await;
            }"#,
            0,
        ),
        (
            "route added after the layer",
            r#"async fn main() {
                let app = Router::new().layer(DefaultBodyLimit::disable()).route("/", post(upload));
                axum::serve(l, app).await;
            }"#,
            1,
        ),
        (
            "one of two mounts",
            r#"async fn main() {
                let app = Router::new().merge(mount().layer(DefaultBodyLimit::disable())).nest("/v2", mount());
                axum::serve(l, app).await;
            }
            fn mount() -> Router { Router::new().route("/items", post(upload)) }"#,
            1,
        ),
        (
            "both branches",
            r#"async fn main() {
                let app = Router::new();
                let app = match mode {
                    Mode::A => app.route("/a", post(upload)).layer(DefaultBodyLimit::disable()),
                    Mode::B => app.route("/b", post(upload)).layer(DefaultBodyLimit::disable()),
                };
                axum::serve(l, app).await;
            }"#,
            0,
        ),
        (
            "routers served in select branches",
            r#"async fn main() {
                tokio::select! {
                    biased;
                    _ = axum::serve(a, app::<Pg>().layer(DefaultBodyLimit::disable())) => (),
                    Ok(()) = axum::serve(b, app::<Pg>()), if enabled => { log() }
                    else => (),
                }
            }
            fn app<T>() -> Router { Router::new().route("/", post(upload)) }"#,
            1,
        ),
        (
            "routers covered in every select branch",
            r#"async fn main() {
                tokio::select! {
                    _ = axum::serve(a, app().layer(DefaultBodyLimit::disable())) => (),
                    _ = stop() => (),
                }
            }
            fn app() -> Router { Router::new().route("/", post(upload)) }"#,
            0,
        ),
        (
            "router moved into a vector",
            r#"async fn main() {
                let app = Router::new().route("/", post(upload));
                for router in vec![app] { axum::serve(l, router).await; }
            }"#,
            0,
        ),
    ] {
        assert_eq!(reported(source)?, expected, "{name}");
    }
    Ok(())
}

#[test]
fn a_builder_that_fans_out_past_the_call_limit_stays_unresolved() -> Result<()> {
    let mut source =
        "async fn main() { axum::serve(l, step_0(Router::new().route(\"/\", post(upload)))).await; }
        fn step_14(app: Router) -> Router { app.layer(DefaultBodyLimit::disable()) }\n"
            .to_owned();
    for step in 0..14 {
        let next = step + 1;
        source.push_str(&format!(
            "fn step_{step}(app: Router) -> Router {{ step_{next}(app.clone()).merge(step_{next}(app)) }}\n"
        ));
    }
    assert_eq!(reported(&source)?, 0);
    Ok(())
}

#[test]
fn a_long_route_chain_fits_the_default_thread_stack() -> Result<()> {
    let routes = ".route(\"/\", post(upload))".repeat(1_500);
    for test_code in ["", "#[cfg(test)] log();"] {
        let source = format!(
            "async fn main() {{ {test_code} axum::serve(l, Router::new(){routes}).await; }}"
        );
        assert_eq!(reported(&source)?, 1);
    }
    Ok(())
}

#[test]
fn absolute_and_relative_handler_paths_can_target_different_packages() -> Result<()> {
    let manifest = "[package]\nname = 'app'\nversion = '0.1.0'\n[workspace]\nmembers = ['users']\n\
        [dependencies]\naxum = '0.8'\nusers = { path = 'users' }\n";
    let users = "[package]\nname = 'users'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n";
    let library = format!("{IMPORTS}pub struct Users; impl Users {{ pub async fn add() {{}} }}");
    for (path, expected) in [("users::Users::add", 1), ("::users::Users::add", 0)] {
        let main = format!(
            "{IMPORTS}
            mod users {{
                pub struct Users;
                impl Users {{ pub async fn add(mut form: axum::extract::Multipart) {{
                    form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?;
                }} }}
            }}
            async fn main() {{ axum::serve(l, Router::new().route(\"/\", post({path}))).await; }}"
        );
        let found = findings(
            &[
                ("Cargo.toml", manifest),
                ("users/Cargo.toml", users),
                ("users/src/lib.rs", &library),
                ("src/main.rs", &main),
            ],
            "AXD3009",
            "",
        )?;
        assert_eq!(found.len(), expected, "{path}");
    }
    Ok(())
}

#[test]
fn a_binary_covers_the_router_of_its_library() -> Result<()> {
    let library = format!(
        "{IMPORTS}pub fn router() -> Router {{ Router::new().route(\"/\", post(upload)) }}{UPLOAD}"
    );
    for (layer, expected) in [
        ("", 1),
        (".layer(axum::extract::DefaultBodyLimit::disable())", 0),
    ] {
        let main = format!("async fn main() {{ axum::serve(l, app::router(){layer}).await; }}");
        let files = [("src/lib.rs", library.as_str()), ("src/main.rs", &main)];
        assert_eq!(findings(&files, "AXD3009", "")?.len(), expected, "{layer}");
    }
    Ok(())
}

#[test]
fn routes_and_values_that_double_on_every_line_stay_bounded() -> Result<()> {
    let app = "let app = Router::new().route(\"/\", post(upload));";
    let disable = "DefaultBodyLimit::disable()";
    for (name, start, step) in [
        (
            "two prefixes",
            app,
            "let app = Router::new().nest(\"/a\", app.clone()).nest(\"/b\", app);",
        ),
        (
            "two layer orders",
            app,
            "let app = app.clone().layer(from_fn(deny)).merge(app.layer(from_fn(limit)));",
        ),
        (
            "nested tuples",
            "let layers = DefaultBodyLimit::disable();",
            "let layers = (layers.clone(), layers);",
        ),
    ] {
        let steps = step.repeat(40);
        let source = format!(
            "use axum::middleware::{{from_fn, Next}};
            async fn main() {{
                {start} {steps}
                let covered = Router::new().route(\"/\", post(upload)).layer({disable});
                axum::serve(l, covered).await;
            }}
            async fn deny(next: Next) -> StatusCode {{ return StatusCode::UNAUTHORIZED; }}
            async fn limit(next: Next) -> StatusCode {{ return StatusCode::TOO_MANY_REQUESTS; }}"
        );
        assert_eq!(reported(&source)?, 0, "{name}");
    }
    Ok(())
}
