use axum::{routing::get, Router};
use tower_http::trace::TraceLayer;

fn app() -> Router {
    Router::new()
        .route_layer(TraceLayer::new_for_http())
        .route("/health", get(health))
}

async fn health() -> &'static str {
    "ok"
}
