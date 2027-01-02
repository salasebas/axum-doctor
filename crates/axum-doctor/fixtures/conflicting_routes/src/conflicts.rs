use axum::{routing::get, routing::post, Router};

pub fn repeated_method() -> Router {
    Router::new().route("/repeated", get(|| async {}).get(|| async {}))
}

pub fn capture_names() -> Router {
    Router::new()
        .route("/users/{id}", get(show))
        .nest("/users", Router::new().route("/{name}", post(show)))
}

pub fn wildcards() -> Router {
    Router::new()
        .route("/files/{owner}/{file}", get(show))
        .route("/files/{*path}", get(show))
}

pub fn services() -> Router {
    Router::new()
        .route("/assets", get(show))
        .nest_service("/assets", get(show))
}

async fn show() {}
