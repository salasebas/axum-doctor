use axum::{routing::get, Router};

pub fn app() -> Router {
    Router::new()
        .route("/", get(show).post(show).head(show))
        .route("/users/{id}", get(show))
        .route("/users/{id}", axum::routing::post(show))
        .route("/users/{user_id}/posts", get(show))
        .route("/users/{id}/{{literal}}", get(show))
        .route("/files/{*path}", get(show))
        .route("/files/", get(show))
        .route("/files/readme", get(show))
        .nest_service("/assets", get(show))
        .route("/assets/logo", get(show))
}

pub fn alternatives() -> Router {
    let app = Router::new();
    #[cfg(feature = "ids")]
    let app = app.route("/items/{id}", get(show));
    #[cfg(not(feature = "ids"))]
    let app = app.route("/items/{name}", axum::routing::post(show));
    app
}

async fn show() {}
