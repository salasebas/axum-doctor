use axum::{routing::get, Router};

pub fn routes() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/{id}", get(show))
}

async fn index() -> &'static str {
    "sessions"
}

async fn show() -> &'static str {
    "session"
}
