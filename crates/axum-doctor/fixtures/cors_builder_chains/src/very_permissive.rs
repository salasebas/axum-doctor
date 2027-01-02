pub fn policies() {
    let app = Router::new().layer(
        CorsLayer::very_permissive()
            .allow_credentials(true)
            .allow_origin(Any),
    );
}
