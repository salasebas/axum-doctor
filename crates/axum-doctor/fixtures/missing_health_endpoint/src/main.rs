use axum::{routing::post, Json, Router};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tokio::spawn(serve_metrics());
    let listener = TcpListener::bind("0.0.0.0:3000").await?;
    let app = Router::new().route("/orders", post(create_order));
    axum::serve(listener, app).await
}

async fn create_order(Json(order): Json<String>) -> String {
    order
}

async fn serve_metrics() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:9000").await?;
    axum::serve(listener, Router::new().route("/import", post(create_order))).await
}
