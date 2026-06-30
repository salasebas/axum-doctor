use axum::{routing::get, Router};

fn app() -> Router {
    Router::new()
        .route("/users/{id}", get(show))
        .route("/users/{user_id}", get(show))
}

async fn show() -> &'static str {
    "ok"
}
