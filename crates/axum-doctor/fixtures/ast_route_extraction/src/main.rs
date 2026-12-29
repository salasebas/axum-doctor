use axum::{
    routing::{delete, get, post},
    Router,
};

struct CurrentUser;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();

    let _route_text = r#".route("/from-string", post(crate::handlers::create))"#;
    // .route("/from-comment", post(crate::handlers::create))

    let app = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/qualified", post(crate::handlers::create))
        .route("/self-delete", delete(self::destroy))
        .route(
            "/chained",
            get(handlers::list).post(crate::handlers::create),
        )
        .route("/duplicate-name", get(crate::duplicate_b::shared))
        .fallback(not_found);

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> &'static str {
    "ok"
}

async fn ready() -> &'static str {
    "ok"
}

async fn destroy(_user: CurrentUser) -> &'static str {
    "deleted"
}

async fn not_found() -> &'static str {
    "not found"
}

mod handlers {
    use super::CurrentUser;

    pub async fn list() -> &'static str {
        "ok"
    }

    pub async fn create(_user: CurrentUser) -> &'static str {
        let _client = reqwest::Client::new();
        "created"
    }
}

mod duplicate_a {
    pub async fn shared() -> &'static str {
        "wrong"
    }
}

mod duplicate_b {
    pub async fn shared() -> &'static str {
        "right"
    }
}
