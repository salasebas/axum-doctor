pub fn policies(origin: AllowOrigin, credentials: bool) {
    let app = Router::new().layer(
        (CorsLayer::new().allow_origin(Any).allow_credentials(true))
            .allow_origin(AllowOrigin::exact(exact)),
    );
    let app = Router::new().layer(
        CorsLayer::permissive()
            .allow_credentials(true)
            .allow_origin(origin)
            .allow_methods([Method::GET])
            .allow_headers(AllowHeaders::mirror_request())
            .expose_headers([ETAG]),
    );
    let app = Router::new().layer(
        CorsLayer::new()
            .allow_origin(Any)
            .allow_credentials(true)
            .allow_credentials(credentials),
    );
    let app = Router::new().layer(
        CorsLayer::permissive()
            .allow_credentials(true)
            .allow_credentials(false),
    );
    let app = Router::new().layer(OtherLayer::new().allow_origin(Any).allow_credentials(true));
    let app = Router::new().layer(builder.allow_origin(Any).allow_credentials(true));
}
