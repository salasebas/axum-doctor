use axum::{routing::get, Router as AxumRouter};

async fn show() {}

pub fn aliased() -> AxumRouter {
    AxumRouter::new()
        .route("/a", get(show))
        .layer(axum::Extension(42))
        .route("/b", get(show))
}

pub fn default_router() -> AxumRouter {
    use axum::Router;
    Router::default()
        .route("/a", get(show))
        .layer(axum::Extension(42))
        .route("/b", get(show))
}

pub fn local_alias() -> AxumRouter {
    use axum::Router as Local;
    Local::default()
        .route("/a", get(show))
        .layer(axum::Extension(42))
        .route("/b", get(show))
}

fn shadowed() {
    use other::Router as AxumRouter;
    AxumRouter::new().route("/shadowed", get(show))
}

mod other {
    use axum::routing::get;
    use unrelated::Router as AxumRouter;
    #[cfg(test)]
    use axum::Router as TestRouter;

    fn app() {
        let unrelated = AxumRouter::default().route("/other", get(show));
        let local = Local::new().route("/leaked", get(show));
        let test = TestRouter::new().route("/test", get(show));
    }
}
