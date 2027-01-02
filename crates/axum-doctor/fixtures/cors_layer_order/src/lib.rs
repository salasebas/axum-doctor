use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{DefaultBodyLimit, Request},
    http::StatusCode,
    middleware::{from_fn, Next},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use governor::middleware::NoOpMiddleware;
use tower::ServiceBuilder;
use tower_governor::{governor::GovernorConfig, key_extractor::PeerIpKeyExtractor, GovernorLayer};
use tower_http::{cors::CorsLayer, limit::RequestBodyLimitLayer, timeout::TimeoutLayer};

mod valid;

type Limits = Arc<GovernorConfig<PeerIpKeyExtractor, NoOpMiddleware>>;

pub fn conditional_limiter(limits: Option<Limits>) -> Router {
    let mut app = api().layer(CorsLayer::new());
    if let Some(limits) = limits {
        app = app.layer(GovernorLayer::new(limits));
    }
    app
}

pub fn conditional_cors(enabled: bool) -> Router {
    let mut app = api();
    if enabled {
        app = app.layer(cors());
    }
    app.layer(from_fn(deadline))
}

pub fn service_builder() -> Router {
    api().layer(
        ServiceBuilder::new()
            .layer(timeout())
            .layer(CorsLayer::new()),
    )
}

pub fn nested() -> Router {
    let api = api().layer(CorsLayer::new());
    Router::new()
        .nest("/api", api)
        .layer(from_fn(require_token))
}

pub fn merged() -> Router {
    Router::new()
        .merge(api().layer(CorsLayer::new()))
        .layer(RequestBodyLimitLayer::new(1024))
        .layer(DefaultBodyLimit::max(1024))
}

fn api() -> Router {
    Router::new().route("/", get(|| async {}))
}

fn cors() -> CorsLayer {
    CorsLayer::new()
}

fn timeout() -> TimeoutLayer {
    TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(10))
}

async fn require_token(request: Request, next: Next) -> Response {
    if !request.headers().contains_key("authorization") {
        return unauthorized();
    }
    next.run(request).await
}

fn unauthorized() -> Response {
    StatusCode::UNAUTHORIZED.into_response()
}

async fn deadline(request: Request, next: Next) -> Response {
    tokio::time::timeout(Duration::from_secs(10), next.run(request))
        .await
        .unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())
}
