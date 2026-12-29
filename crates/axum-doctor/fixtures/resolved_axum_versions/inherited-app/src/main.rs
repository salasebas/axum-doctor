use axum::{routing::get, Router};

fn app() -> Router {
    Router::new().route("/files/*path", get(show))
}

async fn show() -> &'static str {
    "ok"
}
