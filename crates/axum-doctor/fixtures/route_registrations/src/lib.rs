use axum::{routing::get, Router};

pub fn paths() -> Router {
    tracing_subscriber::fmt::init();
    Router::new()
        .route("/health/", get(show))
        .route("/ready", get(show))
        .route("/users", get(show))
        .route("/users/", get(show))
        .route("/users/{id}", get(show))
        .route("/users//{id}", get(show))
        .route("/api", get(show))
        .nest("/api/", Router::new().route("/", get(show)))
        .route("/v1/users/{id}", get(show))
        .route("/v1//users/{id}/", get(show))
        .nest("/v1", Router::new().route("//users/{name}/", get(show)))
        .fallback(show)
        .layer(TraceLayer::new_for_http())
        .layer(SetRequestIdLayer::new())
        .layer(DefaultBodyLimit::max(1024))
        .layer(TimeoutLayer::new())
}

pub fn services(path: &str) -> Router {
    Router::new()
        .route_service(path, service())
        .route_layer(auth())
        .layer(trace())
        .nest_service("/files", service())
        .layer(TimeoutLayer::new())
}

pub fn composed(prefix: &str) -> Router {
    let files = Router::new().nest_service(prefix, service());
    let assets = Router::new().route_service("/logo", service());
    Router::new()
        .merge(files)
        .nest("/assets", assets)
        .route_layer(auth())
        .layer(TimeoutLayer::new())
}

pub fn empty() -> Router {
    Router::new().fallback(show).route_layer(auth())
}

async fn show() {}
