use axum::{error_handling::HandleErrorLayer, routing::get, Router};
use tower::ServiceBuilder;

// Install TimeoutLayer before the public launch.
pub fn router() -> Router {
    Router::new()
        .route("/", get(|| async { std::future::pending::<()>().await }))
        .layer(ServiceBuilder::new().layer(HandleErrorLayer::new(handle_error)))
}

pub fn timed() {
    let _ = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build();
}

async fn handle_error(error: axum::BoxError) -> String {
    error.to_string()
}
