mod conflict;
mod explicit_origin;
mod exposed_headers;
mod overrides;
mod reverse;
mod very_permissive;

pub fn policies() {
    let public = CorsLayer::new().allow_origin(Any);
    let private = CorsLayer::new().allow_origin(exact).allow_credentials(true);
    let app = Router::new().layer(public).layer(private);
}
