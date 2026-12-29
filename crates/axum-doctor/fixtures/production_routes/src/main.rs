use axum::{routing::get, Router};
use std::net::TcpListener;

fn main() {
    let _app = app();
    let _ephemeral = TcpListener::bind("127.0.0.1:0");
    let _fixed = TcpListener::bind("127.0.0.1:8080");
}

fn app() -> Router {
    #[cfg(test)]
    let _debug: Router = Router::new().route("/debug", get(ready));
    Router::new().route("/ready", get(ready))
}

async fn ready() {}

#[cfg(test)]
use tower_http::trace::TraceLayer;

#[cfg(test)]
mod checks;

#[cfg(test)]
mod inline {
    use super::*;

    fn stub() {
        let _app = Router::new().nest("/stub", app()).route("/health", get(ready));
        let _listener = TcpListener::bind("127.0.0.1:8081");
    }
}

#[test]
fn sync_stub() {
    let _app: Router = Router::new().route("/sync", axum::routing::post(ready));
    let _listener = TcpListener::bind("127.0.0.1:8082");
}

#[tokio::test]
async fn async_stub() -> std::io::Result<()> {
    let app: Router = Router::new()
        .route("/async", axum::routing::post(ready))
        .layer(tower_http::cors::CorsLayer::permissive().allow_credentials(true));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8083").await?;
    axum::serve(listener, app).await
}
