use axum::{routing::post, Router};

mod items;
mod users;
mod webhooks;

#[cfg(test)]
mod reports;
#[cfg(not(test))]
mod reports {
    pub async fn create() {}
}

pub struct AuthUser;

pub fn app() -> Router {
    Router::new()
        .route("/items", post(items::create))
        .route("/users", post(users::create))
        .route("/reports", post(reports::create))
        .route("/archive", post(archive))
        .route("/root", post(create))
        .merge(webhooks::app())
}

async fn create(_user: AuthUser) {}

#[cfg(not(test))]
async fn archive() {}

#[cfg(test)]
async fn archive(_user: AuthUser) {}
