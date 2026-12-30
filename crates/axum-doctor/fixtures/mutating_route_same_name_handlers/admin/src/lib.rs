use axum::{routing::post, Router};

mod items;

pub struct AuthUser;

pub fn app() -> Router {
    Router::new().route("/admin/items", post(items::create))
}
