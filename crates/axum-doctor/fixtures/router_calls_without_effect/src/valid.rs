use axum::{
    extract::Request,
    http::StatusCode,
    routing::{any, get, put},
    Router,
};
use tower::Layer;
use tower_http::normalize_path::{NormalizePath, NormalizePathLayer};

use crate::{method_not_allowed, users};

pub fn wrapped() -> NormalizePath<Router> {
    NormalizePathLayer::trim_trailing_slash().layer(users())
}

pub fn inner_service() -> Router {
    Router::new()
        .route("/health", get(|| async {}))
        .fallback_service(users())
        .layer(NormalizePathLayer::trim_trailing_slash())
}

pub fn fallback_reads_the_uri() -> Router {
    users()
        .fallback(|request: Request| async move { request.uri().to_string() })
        .layer(NormalizePathLayer::trim_trailing_slash())
}

pub fn fallback_after_routes() -> Router {
    Router::new()
        .nest("/api", users())
        .method_not_allowed_fallback(method_not_allowed)
}

pub fn fallback_repeated() -> Router {
    Router::new()
        .method_not_allowed_fallback(method_not_allowed)
        .merge(users())
        .method_not_allowed_fallback(method_not_allowed)
}

pub fn later_routes_need_no_fallback() -> Router {
    users()
        .method_not_allowed_fallback(method_not_allowed)
        .route("/users", put(|| async {}))
        .route("/any", any(|| async {}))
        .route(
            "/own",
            get(|| async {}).fallback(|| async { StatusCode::GONE }),
        )
}
