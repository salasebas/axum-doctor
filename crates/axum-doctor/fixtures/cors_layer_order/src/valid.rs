use axum::{
    extract::{DefaultBodyLimit, Request},
    http::{HeaderValue, StatusCode},
    middleware::{from_fn, Next},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use crate::{api, cors, require_token, timeout};

pub fn cors_last() -> Router {
    api()
        .layer(from_fn(require_token))
        .layer(timeout())
        .layer(cors())
        .layer(TraceLayer::new_for_http())
}

pub fn cors_first_in_builder() -> Router {
    api().layer(ServiceBuilder::new().layer(cors()).layer(timeout()))
}

pub fn covered_by_outer_cors() -> Router {
    let api = api().layer(CorsLayer::new()).layer(timeout());
    Router::new().nest("/api", api).layer(CorsLayer::new())
}

pub fn extractor_limit() -> Router {
    api().layer(cors()).layer(DefaultBodyLimit::max(1024))
}

pub fn untrusted_host() -> Router {
    api().layer(cors()).layer(from_fn(check_host))
}

pub fn inspected_status() -> Router {
    api().layer(cors()).layer(from_fn(count_failures))
}

pub fn headers_by_hand() -> Router {
    api().layer(cors()).layer(from_fn(require_token_with_cors))
}

pub fn cors_on_one_route() -> Router {
    Router::new()
        .route("/status", get(|| async {}).layer(cors()))
        .layer(timeout())
}

pub fn separate_routers() -> Router {
    Router::new()
        .nest("/public", api().layer(cors()))
        .nest("/private", api().layer(from_fn(require_token)))
}

async fn check_host(request: Request, next: Next) -> Response {
    if request.headers().get("host") != Some(&HeaderValue::from_static("localhost")) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

async fn count_failures(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    if response.status() == StatusCode::UNAUTHORIZED {
        tracing::warn!("unauthorized");
    }
    response
}

async fn require_token_with_cors(request: Request, next: Next) -> Response {
    if !request.headers().contains_key("authorization") {
        return (
            StatusCode::UNAUTHORIZED,
            [("access-control-allow-origin", "https://app.example")],
        )
            .into_response();
    }
    next.run(request).await
}
