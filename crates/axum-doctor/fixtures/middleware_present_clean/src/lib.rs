use axum::{routing::get, Router};

pub fn app() -> Router {
    tracing_subscriber::fmt::init();
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .fallback(not_found)
        .layer(TraceLayer::new_for_http())
        .layer(SetRequestIdLayer::new())
        .layer(PropagateRequestIdLayer::new())
        .layer(TimeoutLayer::new(std::time::Duration::from_secs(30)))
        .layer(DefaultBodyLimit::max(1024))
}

async fn health() -> &'static str {
    "ok"
}

async fn ready() -> &'static str {
    check_dependencies().await
}

async fn not_found() -> &'static str {
    "not found"
}

