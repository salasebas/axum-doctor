mod offloaded;
mod password;

use std::process::Command;
use std::thread;
use std::time::Duration;

use axum::routing::{get, post};
use axum::Router;

pub fn app() -> Router {
    Router::new()
        .route("/login", post(login))
        .route("/register", post(register))
        .route("/version", get(version))
        .route("/wait", get(wait))
        .route("/proxy", get(proxy))
        .merge(offloaded::routes())
}

async fn login(body: String) -> &'static str {
    if password::verify(&body, "stored") {
        "ok"
    } else {
        "denied"
    }
}

async fn register(body: String) -> String {
    password::store(body).await
}

async fn version() -> Vec<u8> {
    let mut command = Command::new("git");
    command.arg("--version");
    command.output().map(|output| output.stdout).unwrap_or_default()
}

async fn wait() {
    thread::sleep(Duration::from_millis(50));
}

async fn proxy() -> String {
    reqwest::blocking::get("http://localhost")
        .and_then(|response| response.text())
        .unwrap_or_default()
}
