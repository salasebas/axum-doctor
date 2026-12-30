mod conflict;
mod overrides;
mod reverse;
mod very_permissive;

pub fn policies() {
    let public = CorsLayer::new().allow_origin(Any);
    let private = CorsLayer::new().allow_origin(exact).allow_credentials(true);
}
