pub fn policies() {
    let app = Router::new().layer(
        CorsLayer::new()
            .allow_origin(exact)
            .expose_headers(Any)
            .allow_credentials(true),
    );
}
