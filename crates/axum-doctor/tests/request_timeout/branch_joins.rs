use axum_doctor::Severity;

use super::{assert_severities, diagnostics, write_package};

#[test]
fn a_helper_that_mounts_twice_keeps_each_mount_apart_when_branches_join(
) -> Result<(), Box<dyn std::error::Error>> {
    let source = |body: &str| {
        format!(
            r#"pub fn app(mode: Mode) -> Router {{ {body} }}
            fn mount(app: Router, prefix: &str) -> Router {{
                app.route(&format!("{{prefix}}/items"), get(handler))
            }}"#
        )
    };
    assert_severities(&[
        (
            "second mount added after the layer",
            source(
                r#"let app = mount(Router::new(), "/v1").layer(TimeoutLayer::new(LIMIT));
                let mut app = mount(app, "/v2");
                if mode.traced() { app = app.layer(TraceLayer::new_for_http()); }
                app"#,
            ),
            &[Severity::Warn],
        ),
        (
            "both mounts added in later arms",
            source(
                r#"let app = Router::new().route("/health", get(|| async {}));
                match mode {
                    Mode::Off => app,
                    Mode::Plain => mount(mount(app, "/v1"), "/v2"),
                    Mode::Limited => mount(mount(app, "/v1"), "/v2").layer(TimeoutLayer::new(LIMIT)),
                }"#,
            ),
            &[],
        ),
    ])
}

#[test]
fn joined_branches_list_routes_in_the_order_they_first_appear(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let source = r#"fn extra() -> Router { Router::new().route("/extra", get(handler)) }
    pub fn app(mode: Mode) -> Router {
        let app = Router::new().route("/shared", get(handler));
        match mode {
            Mode::First => app.route("/z", get(handler)),
            Mode::Second => {
                let shared = get(handler);
                app.route("/a", shared.clone()).route("/b", shared).merge(extra())
            }
            Mode::Third => extra().merge(app),
        }
    }
    async fn handler() { load().await }
    "#;
    write_package(temp.path(), "service", "", &[("src/lib.rs", source)])?;
    let routes = diagnostics(temp.path())?
        .into_iter()
        .flat_map(|diagnostic| diagnostic.evidence)
        .map(|evidence| evidence.value)
        .collect::<Vec<_>>();
    assert_eq!(
        routes,
        ["/shared (src/lib.rs:3), /z (src/lib.rs:5), /a (src/lib.rs:8), /b (src/lib.rs:8), /extra (src/lib.rs:1)"]
    );
    Ok(())
}
