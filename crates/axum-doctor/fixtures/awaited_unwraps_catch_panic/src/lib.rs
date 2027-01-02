use axum::{routing::get, Router};
use tower_http::catch_panic::CatchPanicLayer;

pub fn app() -> Router {
    Router::new()
        .route("/", get(home))
        .layer(CatchPanicLayer::new())
}

async fn home() -> String {
    load().await.unwrap()
}
