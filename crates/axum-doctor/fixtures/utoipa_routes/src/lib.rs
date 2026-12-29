use axum::{routing::get, Router};
use utoipa_axum::routes;

fn app() -> Router {
    let (router, _) = BaseOpenApi::router()
        .routes(routes!(list, create))
        .routes(external_routes())
        .split_for_parts();

    router.route("/users/:id", get(show))
}

async fn show() {}
