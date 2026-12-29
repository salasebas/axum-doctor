use axum::{routing::get, Router};

#[derive(Clone)]
struct AppState;

fn app() -> Router {
    let api = api_routes();

    let mut status_routes = Router::new();
    status_routes = status_routes.route("/status", get(status));
    status_routes = status_routes.layer(trace_layer());

    let admin = Router::new()
        .route("/dashboard", get(admin_dashboard))
        .fallback(admin_fallback);

    Router::new()
        .nest("/api", api)
        .merge(status_routes)
        .merge(admin)
        .route("/later", get(later))
        .layer(compression_layer())
        .with_state(AppState)
        .merge(external_router())
        .fallback(not_found)
}

fn api_routes() -> Router {
    Router::new()
        .route("/users", get(list_users))
        .route_layer(auth_layer())
}

fn auth_layer() -> &'static str {
    "auth"
}

fn compression_layer() -> &'static str {
    "compression"
}

fn trace_layer() -> &'static str {
    "trace"
}

fn external_router() -> Router {
    todo!()
}

async fn list_users() -> &'static str {
    "users"
}

async fn status() -> &'static str {
    "ok"
}

async fn admin_dashboard() -> &'static str {
    "admin"
}

async fn later() -> &'static str {
    "later"
}

async fn admin_fallback() -> &'static str {
    "admin fallback"
}

async fn not_found() -> &'static str {
    "not found"
}
