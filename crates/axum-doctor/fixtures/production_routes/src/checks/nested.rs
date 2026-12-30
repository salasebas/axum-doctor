use axum::{routing::post, Router};
use std::net::TcpListener;

fn stub() {
    let _app: Router = Router::new().route("/nested", post(crate::ready));
    let _listener = TcpListener::bind("127.0.0.1:8084");
}
