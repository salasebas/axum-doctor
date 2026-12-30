pub fn policies(origin: AllowOrigin, credentials: bool) {
    let _ = (CorsLayer::new().allow_origin(Any).allow_credentials(true))
        .allow_origin(AllowOrigin::exact(exact));
    let _ = CorsLayer::permissive()
        .allow_credentials(true)
        .allow_origin(origin);
    let _ = CorsLayer::new()
        .allow_origin(Any)
        .allow_credentials(true)
        .allow_credentials(credentials);
    let _ = CorsLayer::permissive()
        .allow_credentials(true)
        .allow_credentials(false);
    let _ = OtherLayer::new().allow_origin(Any).allow_credentials(true);
    let _ = builder.allow_origin(Any).allow_credentials(true);
}
