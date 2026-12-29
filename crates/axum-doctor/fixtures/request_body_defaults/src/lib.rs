use axum::{routing::post, Json, Router};

pub fn router() -> Router {
    Router::new()
        .route("/items", post(save))
        .route("/refresh", post(|| async {}))
}

async fn save(Json(_body): Json<String>) -> &'static str {
    "ok"
}
