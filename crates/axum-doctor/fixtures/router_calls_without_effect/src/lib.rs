use axum::{http::StatusCode, routing::get, Router};
use tower::ServiceBuilder;
use tower_http::normalize_path::NormalizePathLayer;

mod valid;

pub fn normalized_after_routing() -> Router {
    users()
        .fallback(not_found)
        .layer(NormalizePathLayer::trim_trailing_slash())
}

pub fn normalized_in_builder() -> Router {
    let layers = ServiceBuilder::new().layer(NormalizePathLayer::trim_trailing_slash());
    Router::new().nest("/api", users()).layer(layers)
}

pub fn fallback_before_route() -> Router {
    Router::new()
        .method_not_allowed_fallback(method_not_allowed)
        .route("/", get(|| async {}))
}

pub fn fallback_before_merge() -> Router {
    let app = Router::new()
        .route("/", get(|| async {}))
        .method_not_allowed_fallback(method_not_allowed);
    app.merge(users())
}

fn users() -> Router {
    Router::new().route("/users", get(|| async {}))
}

async fn not_found() -> StatusCode {
    StatusCode::NOT_FOUND
}

async fn method_not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}
