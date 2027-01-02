use axum::{
    routing::{get, post},
    Router,
};
use tower_http::cors::CorsLayer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = Router::new()
        .route("/users/:id", get(show_user))
        .route("/users/{user_id}", get(show_user))
        .route("/users", post(create_user))
        .layer(CorsLayer::permissive().allow_credentials(true));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn show_user() -> String {
    "ok".to_string()
}

async fn create_user() -> String {
    let _client = reqwest::Client::new();
    let _secret = std::env::var("JWT_SECRET").unwrap();
    "ok".to_string()
}
