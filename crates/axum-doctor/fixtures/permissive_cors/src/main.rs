use axum::{routing::get, Router};
use tower_http::cors::CorsLayer;

fn app() -> Router {
    Router::new()
        .route("/health", get(health))
        .layer(CorsLayer::permissive())
}

async fn health() -> &'static str {
    "ok"
}
