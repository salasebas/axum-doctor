use std::process::Command as StdCommand;
use std::time::Duration;

use argon2::Argon2;
use axum::routing::{get, post};
use axum::Router;
use tokio::process::Command;

use crate::password;

pub fn routes() -> Router {
    Router::new()
        .route("/offloaded/login", post(login))
        .route("/offloaded/version", get(version))
        .route("/offloaded/wait", get(wait))
}

async fn login(body: String) -> String {
    hash_password(&body).await;
    let valid = tokio::task::spawn_blocking(move || password::verify(&body, "stored")).await;
    valid.unwrap_or(false).to_string()
}

async fn hash_password(password: &str) {
    let password = password.to_owned();
    let _ = tokio::task::spawn_blocking(move || Argon2::default().hash_password(password.as_bytes()))
        .await;
}

async fn version() -> Vec<u8> {
    let _ = tokio::task::block_in_place(|| StdCommand::new("git").status());
    let output = Command::new("git").arg("--version").output().await;
    output.map(|output| output.stdout).unwrap_or_default()
}

async fn wait() {
    tokio::time::sleep(Duration::from_millis(50)).await;
}

pub fn warm_up() {
    std::thread::sleep(Duration::from_millis(50));
}
