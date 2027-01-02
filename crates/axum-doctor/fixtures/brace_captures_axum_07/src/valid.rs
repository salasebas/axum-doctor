use axum::{routing::get, Router};

pub fn app() -> Router {
    Router::new()
        .route("/users/:id", get(show))
        .route("/files/*path", get(show))
        .route("/{{literal}}", get(show))
        .nest("/", Router::new().route("/health", get(show)))
        .nest("empty", Router::new())
}

async fn show() {}
