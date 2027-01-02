pub fn policies() {
    let private = CorsLayer::new().allow_origin(exact).allow_credentials(true);
    let app = Router::new()
        .layer(
            tower_http::cors::CorsLayer::permissive()
                .allow_credentials(false)
                .allow_credentials(true),
        )
        .layer(
            CorsLayer::default()
                .allow_credentials(true)
                .allow_origin(Any),
        );
}
