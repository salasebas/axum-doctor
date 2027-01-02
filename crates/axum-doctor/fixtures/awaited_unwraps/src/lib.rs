use axum::{extract::State, http::HeaderValue, routing::get, Router};

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/reported", get(reported))
        .route("/skipped", get(skipped))
        .with_state(state)
}

async fn reported(State(state): State<AppState>) -> String {
    let user = sqlx::query_as("SELECT 1").fetch_one(&state.pool).await.unwrap();
    let file = tokio::fs::read("avatar").await.expect("avatar");
    let body = state.client.get("https://example.org").send().await.ok().unwrap();
    render(user, file, body)
}

async fn skipped(State(state): State<AppState>, name: Option<String>) -> String {
    CELL.set(1).ok();
    let cached = CELL.get().unwrap();
    if name.is_none() {
        return String::new();
    }
    let name = name.unwrap();
    let header = HeaderValue::from_str("text/plain").unwrap();
    let json = serde_json::to_string(&name).unwrap();
    let count = state.count.lock().unwrap();
    let stored = state.stored.write().await;
    let permit = state.permits.acquire().await.unwrap();
    let hash = tokio::task::spawn_blocking(move || hash(name)).await.unwrap();
    let task = tokio::spawn(async move { refresh().await.unwrap() });
    task.await.unwrap();
    render(cached, header, json, count, stored, permit, hash)
}
