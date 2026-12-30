pub fn policies() {
    let _ = CorsLayer::very_permissive()
        .allow_credentials(true)
        .allow_origin(Any);
}
