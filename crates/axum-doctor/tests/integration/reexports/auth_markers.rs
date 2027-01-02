use axum_doctor::{unstable::build_project_snapshot, ScanOptions};

use super::project;

fn unmarked_routes(options: &ScanOptions) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    Ok(build_project_snapshot(options)?
        .0
        .route_index
        .routes
        .into_iter()
        .filter(|route| route.auth_markers.is_empty())
        .map(|route| route.span.file.to_string())
        .collect())
}

#[test]
fn every_conditional_handler_must_have_an_extractor() -> Result<(), Box<dyn std::error::Error>> {
    for (arg, expected) in [("user: CurrentUser", 0), ("", 1)] {
        let (_temp, options) = project(&[
            ("axum-doctor.toml", "[rules]\nAXD9001 = 'warn'"),
            (
                "src/main.rs",
                r#"mod handlers;
fn app() -> Router { Router::new().route("/items", post(handlers::create)) }"#,
            ),
            (
                "src/handlers.rs",
                &format!(
                    r#"#[cfg(unix)] pub async fn create(user: CurrentUser) {{}}
                #[cfg(not(unix))] pub async fn create({arg}) {{}}"#
                ),
            ),
        ])?;
        assert_eq!(unmarked_routes(&options)?.len(), expected);
    }
    Ok(())
}

#[test]
fn auth_extractors_only_apply_in_their_own_binary() -> Result<(), Box<dyn std::error::Error>> {
    let routes = r#"mod handlers;
fn app() -> Router { Router::new().route("/items", post(handlers::create)) }"#;
    let (_temp, options) = project(&[
        ("axum-doctor.toml", "[rules]\nAXD9001 = 'warn'"),
        ("src/bin/admin/main.rs", routes),
        (
            "src/bin/admin/handlers.rs",
            "pub async fn create(user: CurrentUser) {}",
        ),
        ("src/bin/store/main.rs", routes),
        ("src/bin/store/handlers.rs", "pub async fn create() {}"),
    ])?;
    assert_eq!(unmarked_routes(&options)?, ["src/bin/store/main.rs"]);
    Ok(())
}
