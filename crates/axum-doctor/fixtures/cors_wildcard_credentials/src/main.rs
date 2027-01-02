use axum::{routing::post, Router};
use tower_http::cors::CorsLayer;

fn app() -> Router {
    Router::new()
        .route("/items", post(create))
        .layer(CorsLayer::permissive().allow_credentials(true))
}

async fn create() -> &'static str {
    "created"
}

async fn serve<L>(listener: L) -> std::io::Result<()>
where
    L: axum::serve::Listener,
    L::Addr: std::fmt::Debug,
{
    axum::serve(listener, app()).await
}

fn main() {}
