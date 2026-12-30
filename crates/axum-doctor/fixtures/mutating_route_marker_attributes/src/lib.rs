use axum::{routing::post, Router};

pub fn app() -> Router {
    Router::new()
        .route("/guarded", post(guarded))
        .route("/argument", post(audited))
}

#[auth::require_user]
async fn guarded() {}

#[audit::skip(require_user)]
async fn audited() {}
