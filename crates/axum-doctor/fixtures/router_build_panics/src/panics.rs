use axum::{routing::get, Router};

pub fn nested_at_root() -> Router {
    Router::new().nest("/", users())
}

pub fn service_at_root() -> Router {
    Router::new().nest_service("", get(show))
}

pub fn prefix_without_slash() -> Router {
    Router::new().nest("api", users())
}

pub fn path_without_slash() -> Router {
    Router::new().route("users", get(show))
}

pub fn two_fallbacks() -> Router {
    Router::new()
        .fallback_service(get(show))
        .merge(users().fallback(show))
}

fn users() -> Router {
    Router::new().route("/users", get(show))
}

async fn show() {}
