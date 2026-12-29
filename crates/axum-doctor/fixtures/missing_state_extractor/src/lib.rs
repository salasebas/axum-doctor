use axum::{routing::get, Router};

pub struct AppState {
    pub api_base_url: String,
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/users", get(list_users))
        .with_state(state)
}

async fn list_users() -> &'static str {
    "ok"
}
