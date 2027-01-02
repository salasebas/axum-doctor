use axum::routing::get;
use utoipa_axum::router::OpenApiRouter;

pub fn app() -> OpenApiRouter {
    OpenApiRouter::new().route("/users/{id}", get(show))
}

async fn show() {}
