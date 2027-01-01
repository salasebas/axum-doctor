use axum::{http::StatusCode, routing::post, Router};

pub fn router() -> Router {
    Router::new().route("/new", post(create))
}

async fn create() -> StatusCode {
    StatusCode::CREATED
}
