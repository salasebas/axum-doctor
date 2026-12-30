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
        .route("/marked-in-other-package", post(items::create))
        .route("/marked-in-module", post(users::create))
        .route("/marked-in-test-module", post(reports::create))
        .route("/marked-at-root", post(create))
        .merge(webhooks::app())
}

async fn create(_user: AuthUser) {}
