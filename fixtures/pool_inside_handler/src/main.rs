use axum::{routing::get, Router};

fn app() -> Router {
    Router::new().route("/users", get(list_users))
}

async fn list_users() -> &'static str {
    let _pool = sqlx::PgPool::connect("postgres://localhost/app").await;
    "ok"
}
