use std::time::Duration;

use axum::{error_handling::HandleErrorLayer, http::StatusCode, routing::get, BoxError, Router};
use tower::ServiceBuilder;

pub fn router() -> Router {
    with_middleware(Router::new().route("/items", get(items)))
}

pub fn partner_router() -> Router {
    Router::new()
        .route("/partners", get(items))
        .layer(partner_sdk::middleware())
}

fn with_middleware(router: Router) -> Router {
    router.layer(
        ServiceBuilder::new()
            .layer(HandleErrorLayer::new(timed_out))
            .timeout(Duration::from_secs(10)),
    )
}

async fn timed_out(_: BoxError) -> StatusCode {
    StatusCode::REQUEST_TIMEOUT
}

async fn items() -> &'static str {
    std::future::pending().await
}
