use std::sync::OnceLock;

use axum::{routing::get, Router};

fn app() -> Router {
    Router::new()
        .route("/proxy", get(proxy))
        .route("/helper", get(through_helper))
        .route("/shared", get(through_shared))
}

async fn proxy() -> &'static str {
    let _client = reqwest::Client::new();
    "ok"
}

async fn through_helper() -> &'static str {
    fetch().await
}

async fn fetch() -> &'static str {
    let _client = reqwest::Client::new();
    "ok"
}

async fn through_shared() -> &'static str {
    let _client = shared();
    "ok"
}

fn shared() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| reqwest::Client::new())
}
