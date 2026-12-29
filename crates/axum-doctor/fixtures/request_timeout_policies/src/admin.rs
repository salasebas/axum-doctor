use std::time::Duration;

use axum::{http::StatusCode, routing::get, Router};
use tower_http::timeout::TimeoutLayer;

pub fn router() -> Router {
    Router::new()
        .route("/jobs", get(jobs))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(10),
        ))
        .route("/reports", get(reports))
}

async fn jobs() -> &'static str {
    std::future::pending().await
}

async fn reports() -> &'static str {
    std::future::pending().await
}
