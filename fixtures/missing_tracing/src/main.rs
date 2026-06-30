use axum::{routing::get, Router};

#[tokio::main]
async fn main() {
    let app = Router::new().route("/health", get(health));
    let _ = app;
}

async fn health() -> &'static str {
    "ok"
}
