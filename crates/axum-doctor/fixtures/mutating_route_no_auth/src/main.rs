use axum::{routing::post, Router};

fn app() -> Router {
    Router::new().route("/users", post(create_user))
}

async fn create_user() -> &'static str {
    "created"
}
