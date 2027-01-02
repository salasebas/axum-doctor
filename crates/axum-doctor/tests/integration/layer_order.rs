use std::error::Error;

use crate::support::cases::check_cases;
use crate::support::findings;

const IMPORTS: &str = "use axum::{http::StatusCode, routing::{get, put}, Router};
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer};
async fn list() {}
async fn not_allowed() -> StatusCode { StatusCode::METHOD_NOT_ALLOWED }
fn users() -> Router { Router::new().route(\"/users\", put(list)) }
";

#[test]
fn a_timeout_layer_names_only_the_status_in_the_source() -> Result<(), Box<dyn Error>> {
    let cases = [
        (
            "TimeoutLayer::with_status_code(StatusCode::SERVICE_UNAVAILABLE, LIMIT)",
            "`TimeoutLayer` (503)",
        ),
        (
            "TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, LIMIT)",
            "`TimeoutLayer` (408)",
        ),
        (
            "TimeoutLayer::with_status_code(status, LIMIT)",
            "`TimeoutLayer` (timeout)",
        ),
        ("TimeoutLayer::new(LIMIT)", "`TimeoutLayer` (408)"),
        (
            "tower::timeout::TimeoutLayer::new(LIMIT)",
            "`TimeoutLayer` (timeout)",
        ),
        (
            "tower::ServiceBuilder::new().timeout(LIMIT)",
            "`ServiceBuilder::timeout` (timeout)",
        ),
    ];
    check_cases(
        &cases,
        |(layer, _)| (*layer).to_owned(),
        |(layer, expected), _| {
            let source = format!(
                "{IMPORTS}pub fn app() -> Router {{ users().layer(CorsLayer::new()).layer({layer}) }}"
            );
            let found = findings(&[("src/lib.rs", &source)], "AXD3007", "")?;
            let [finding] = found.as_slice() else {
                return Err(format!("expected one finding: {found:?}").into());
            };
            assert!(finding.message.contains(expected), "{}", finding.message);
            Ok(())
        },
    )
}

#[test]
fn a_method_fallback_covers_routes_by_their_full_path() -> Result<(), Box<dyn Error>> {
    let cases = [
        (
            "same label under a prefix",
            r#"Router::new().route("/users", get(list)).method_not_allowed_fallback(not_allowed).nest("/api", users())"#,
            1,
        ),
        (
            "same path in another router",
            r#"Router::new().nest("/api", users()).method_not_allowed_fallback(not_allowed).route("/api/users", get(list))"#,
            0,
        ),
        (
            "prefix the scan cannot read",
            r#"Router::new().route("/users", get(list)).method_not_allowed_fallback(not_allowed).nest(&prefix(), users())"#,
            0,
        ),
    ];
    check_cases(
        &cases,
        |(name, _, _)| (*name).to_owned(),
        |(_, router, expected), _| {
            let source = format!("{IMPORTS}pub fn app() -> Router {{ {router} }}");
            let found = findings(&[("src/lib.rs", &source)], "AXD3010", "")?;
            assert_eq!(found.len(), *expected, "{found:?}");
            Ok(())
        },
    )
}
