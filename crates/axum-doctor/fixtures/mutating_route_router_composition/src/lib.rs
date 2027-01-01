mod items;

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{from_fn, Next},
    routing::delete,
    Router,
};

pub fn app() -> Router {
    Router::new()
        .nest("/protected", items::router())
        .layer(from_fn(auth_layer))
        .nest("/open", items::router())
}

pub fn public_and_private() -> (Router, Router) {
    let public = Router::new().route("/branches", delete(remove));
    let private = public.clone().layer(from_fn(auth_layer));
    (public, private)
}

async fn auth_layer(_: Request, _: Next) -> StatusCode {
    StatusCode::UNAUTHORIZED
}

async fn remove() -> StatusCode {
    StatusCode::NO_CONTENT
}
