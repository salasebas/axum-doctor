pub fn policies() {
    let private = CorsLayer::new().allow_origin(exact).allow_credentials(true);
    let public = CorsLayer::permissive();
}
