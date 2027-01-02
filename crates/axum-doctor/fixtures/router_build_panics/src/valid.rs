use axum::{routing::get, Router};

pub fn nested_fallback() -> Router {
    Router::new()
        .fallback(show)
        .nest("/api", with_fallback())
        .merge(Router::new().route("/health", get(show)))
}

pub fn reset() -> Router {
    Router::new()
        .fallback(show)
        .merge(with_fallback().reset_fallback())
}

pub fn conditional_reset(api_only: bool) -> Router {
    let mut app = Router::new().fallback(show);
    if api_only {
        app = app.reset_fallback();
    }
    app.merge(with_fallback())
}

pub fn alternatives() -> Router {
    let app = Router::new();
    #[cfg(feature = "ui")]
    let app = app.merge(with_fallback());
    #[cfg(not(feature = "ui"))]
    let app = app.merge(with_fallback());
    app
}

pub fn early_return(enabled: bool) -> Router {
    Router::new().fallback(show).merge(optional(enabled))
}

fn optional(enabled: bool) -> Router {
    if !enabled {
        return Router::new();
    }
    Router::new().fallback(show)
}

fn with_fallback() -> Router {
    Router::new().route("/", get(show)).fallback(show)
}

async fn show() {}
