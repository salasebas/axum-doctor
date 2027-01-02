use axum::{
    routing::{get, post},
    Json, Router,
};
use tokio::net::{TcpListener, UnixListener};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("0.0.0.0:3000").await?;
    let control = UnixListener::bind("/run/orders.sock")?;
    let app = Router::new()
        .route("/ping", get(|| async { "ok" }))
        .route("/orders", post(create_order));
    tokio::try_join!(
        axum::serve(listener, app),
        axum::serve(control, control_routes()),
        serve_debug(),
    )?;
    Ok(())
}

async fn create_order(Json(order): Json<String>) -> String {
    order
}

fn control_routes() -> Router {
    Router::new().route("/reload", post(create_order))
}

async fn serve_debug() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:6060").await?;
    axum::serve(listener, Router::new().route("/profile", post(create_order))).await
}
