use axum::{
    routing::{get, post},
    Json, Router,
};

async fn ok() -> &'static str {
    "ok"
}

async fn load() -> String {
    std::future::pending().await
}

async fn update(Json(name): Json<String>) -> String {
    name.to_uppercase()
}

fn unused() -> Router {
    Router::new().route("/unused", get(load))
}

pub async fn run(listener: tokio::net::TcpListener) -> std::io::Result<()> {
    let app = Router::new()
        .route("/healthz", get(ok))
        .route("/metrics", get(|| async { String::from("requests 0") }));
    axum::serve(listener, app).await
}

pub fn records() -> Router {
    Router::new()
        .route("/ready", get(ok))
        .route("/records", get(load))
}

pub fn names() -> Router {
    Router::new().route("/names", post(update))
}
