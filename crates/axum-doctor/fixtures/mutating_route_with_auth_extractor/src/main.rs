use axum::{routing::post, Router};

struct CurrentUser;

fn app() -> Router {
    Router::new().route("/users", post(create_user))
}

async fn create_user(_user: CurrentUser) -> &'static str {
    "created"
}
