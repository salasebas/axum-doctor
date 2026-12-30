use axum::{routing::post, Router};
use external_webhooks::create;

pub fn app() -> Router {
    Router::new().route("/unresolved-import", post(create))
}
