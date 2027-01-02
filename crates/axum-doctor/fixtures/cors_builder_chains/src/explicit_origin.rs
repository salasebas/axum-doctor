pub fn policies(origin: AllowOrigin) {
    let app = Router::new().layer(
        CorsLayer::permissive()
            .allow_credentials(true)
            .allow_origin(origin),
    );
}
