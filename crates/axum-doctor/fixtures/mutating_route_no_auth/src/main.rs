use axum::{routing::post, Router};

async fn main() {
    axum::serve(listener().await, app()).await;
}

fn app() -> Router {
    Router::new().route("/users", post(create_user))
}

async fn create_user() -> &'static str {
    "created"
}
