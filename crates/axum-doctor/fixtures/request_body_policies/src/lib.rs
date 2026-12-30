use axum::{
    extract::{DefaultBodyLimit, Request},
    routing::post,
    Json, Router,
};

pub fn configured() -> Router {
    Router::new()
        .route("/configured", post(save))
        .layer(DefaultBodyLimit::max(8192))
}

pub fn overridden() -> Router {
    Router::new()
        .route("/items", post(save))
        .route("/refresh", post(|| async {}))
        .layer(DefaultBodyLimit::disable())
        .route("/later", post(save))
}

pub fn custom() -> Router {
    Router::new().route("/custom", post(handle_request))
}

async fn save(Json(_body): Json<String>) {}

async fn handle_request(request: Request) -> String {
    request.uri().to_string()
}
