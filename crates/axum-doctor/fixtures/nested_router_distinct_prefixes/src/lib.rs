use axum::{routing::get, Router};

mod accounts;
mod sessions;

pub fn app() -> Router {
    tracing_subscriber::fmt::init();
    let _middleware = (
        TraceLayer::new_for_http(),
        SetRequestIdLayer::new(),
        DefaultBodyLimit::max(1),
    );
    Router::new()
        .nest("/accounts", accounts::routes())
        .nest("/sessions", sessions::routes())
        .route("/health", get(health))
        .route("/ready", get(ready))
        .fallback(not_found)
        .layer(TimeoutLayer::new())
}

async fn health() -> &'static str {
    "ok"
}

async fn ready() -> &'static str {
    "ok"
}

async fn not_found() -> &'static str {
    "not found"
}
