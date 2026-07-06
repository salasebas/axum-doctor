pub fn cors() {
    let _cors = CorsLayer::new()
        .allow_origin("https://example.test")
        .allow_credentials(true);
}

