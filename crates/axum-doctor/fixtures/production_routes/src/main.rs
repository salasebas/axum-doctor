use axum::{
    routing::{get, post},
    Router,
};
use std::net::TcpListener;

async fn main() {
    let _ephemeral = TcpListener::bind("127.0.0.1:0");
    let fixed = TcpListener::bind("127.0.0.1:8080");
    axum::serve(fixed, app()).with_graceful_shutdown(std::future::pending()).await;
}

fn app() -> Router {
    #[cfg(test)]
    let _debug: Router = Router::new().route("/debug", get(ready));
    Router::new().route("/ready", get(ready)).route(
        "/café",
        post(|| async {
            #[cfg(test)]
            let _ = RequireAuth;
            "ok"
        }),
    )
}

async fn ready() {}

async fn preview() -> std::io::Result<()> {
    println!("preview");
    #[cfg(test)]
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8085").await?;
    #[cfg(test)]
    let _server = axum::serve(listener, app()).with_graceful_shutdown(signal());
    Ok(())
}

async fn signal() {
    println!("stopping");
}

#[cfg(test)]
use tower_http::trace::TraceLayer;

#[cfg(test)]
struct RequireAuth;

#[cfg(test)]
mod checks;

#[cfg(test)]
mod inline {
    use super::*;

    fn stub() {
        let _app = Router::new()
            .nest("/stub", app())
            .route("/health", get(ready));
        let _listener = TcpListener::bind("127.0.0.1:8081");
    }
}

#[test]
fn sync_stub() {
    let _app: Router = Router::new().route("/sync", post(ready));
    let _listener = TcpListener::bind("127.0.0.1:8082");
}

#[tokio::test]
async fn async_stub() -> std::io::Result<()> {
    let app: Router = Router::new()
        .route("/async", post(ready))
        .layer(tower_http::cors::CorsLayer::permissive().allow_credentials(true));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8083").await?;
    let _server = axum::serve(listener, app);
    Ok(())
}
