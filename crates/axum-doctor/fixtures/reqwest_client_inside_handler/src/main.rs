use axum::{routing::get, Router};

fn app() -> Router {
    Router::new().route("/proxy", get(proxy))
}

async fn proxy() -> &'static str {
    let _client = reqwest::Client::new();
    "ok"
}
