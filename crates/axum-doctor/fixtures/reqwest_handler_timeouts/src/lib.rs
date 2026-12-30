use std::time::Duration;

use axum::{http::StatusCode, routing::get, Router};
use reqwest::Client;
use tower_http::timeout::TimeoutLayer;

const URL: &str = "https://example.org";

pub fn app() -> Router {
    Router::new()
        .route("/bounded", get(bounded))
        .route("/unused", get(unused))
        .route("/spawn", get(spawn))
        .route("/mixed", get(mixed))
        .route("/also-called", get(also_called))
        .route("/handoff", get(handoff))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(30),
        ))
        .route("/uncovered", get(mixed))
}

async fn bounded() -> Result<(), StatusCode> {
    let client = Client::builder()
        .build()
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let _ = client.get(URL).send().await;
    Ok(())
}

async fn unused() {
    let _client = Client::builder().user_agent("x").build();
}

async fn spawn() -> Result<(), StatusCode> {
    let client = Client::builder()
        .build()
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    tokio::spawn(async move {
        let _ = client.get(URL).send().await;
    });
    Ok(())
}

async fn mixed() {
    let _client = Client::builder().build();
}

async fn also_called() {
    let _client = Client::builder().build();
}

async fn handoff() {
    dispatch(Client::builder().build());
}

fn dispatch(client: Result<Client, reqwest::Error>) {
    tokio::spawn(async move {
        if let Ok(client) = client {
            let _ = client.get(URL).send().await;
        }
    });
}

pub async fn worker() {
    also_called().await;
    let _client = Client::builder().build();
}

pub fn shared() -> Result<Router, reqwest::Error> {
    let client = Client::builder().build()?;
    Ok(app().layer(axum::Extension(client)))
}
