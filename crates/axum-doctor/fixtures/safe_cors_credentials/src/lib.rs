pub fn app() -> axum::Router {
    let cors = CorsLayer::new()
        .allow_origin("https://example.test")
        .allow_credentials(true);
    axum::Router::new().layer(cors)
}
