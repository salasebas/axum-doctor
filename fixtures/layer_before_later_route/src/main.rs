use axum::{routing::get, Router};
use tower_http::trace::TraceLayer;

fn app() -> Router {
    Router::new()
        .route("/a", get(a))
        .layer(TraceLayer::new_for_http())
        .route("/b", get(b))
}

async fn a() -> &'static str {
    "a"
}

async fn b() -> &'static str {
    "b"
}
