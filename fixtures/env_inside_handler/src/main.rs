use axum::{routing::get, Router};

fn app() -> Router {
    Router::new().route("/config", get(config))
}

async fn config() -> String {
    std::env::var("API_BASE_URL").unwrap_or_default()
}
