use axum::{routing::get, routing::post, Router};

pub fn app() -> Router {
    Router::new()
        .route("/users/{id}", get(show))
        .route("/files/{*path}", get(show))
}

pub fn conflict() -> Router {
    Router::new()
        .route("/teams/:id", get(show))
        .route("/teams/:name", post(show))
}

async fn show() {}
