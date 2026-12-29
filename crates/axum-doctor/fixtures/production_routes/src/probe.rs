use axum::{routing::get, Router};

fn probe(path: &str) -> Router {
    Router::new().route(path, get(|| async { "ok" }))
}
