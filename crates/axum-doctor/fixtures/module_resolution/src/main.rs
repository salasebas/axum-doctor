use axum::{
    routing::{get, post},
    Router,
};

mod api;
mod direct;

pub use crate::api::v1::{self as public_api};
pub use crate::direct::fallback as public_fallback;

use crate::api::{create_user, list_users as imported_list, nested_health};
use crate::direct::local as imported_local;

fn main() {
    let _ = app();
}

pub fn app() -> Router {
    Router::new()
        .route("/users", get(imported_list).post(create_user))
        .route("/local", get(imported_local))
        .route("/detail", get(crate::api::reexported_detail))
        .route("/nested", get(nested_health))
        .route("/status", get(crate::public_api::status))
        .fallback(public_fallback)
}
