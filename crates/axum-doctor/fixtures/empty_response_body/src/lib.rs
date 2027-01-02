use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};

pub async fn unregister() -> Result<Response, StatusCode> {
    Ok((StatusCode::NO_CONTENT, "Unregistered").into_response())
}

pub async fn delete() -> impl IntoResponse {
    (StatusCode::NO_CONTENT, Json("deleted"))
}

pub async fn unchanged() -> Response {
    (StatusCode::NOT_MODIFIED, "not modified").into_response()
}

pub async fn deleted() -> StatusCode {
    StatusCode::NO_CONTENT
}

pub async fn logout() -> impl IntoResponse {
    (StatusCode::NO_CONTENT, [(header::CACHE_CONTROL, "no-store")])
}

pub async fn empty() -> Response {
    (StatusCode::NO_CONTENT, "").into_response()
}

pub async fn cached(etag: String, page: String) -> Response {
    (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)], page).into_response()
}

pub async fn created() -> Response {
    (StatusCode::CREATED, "created").into_response()
}

pub fn summary() -> Result<(StatusCode, &'static str), StatusCode> {
    let skipped: Result<_, StatusCode> = Ok((StatusCode::NO_CONTENT, "skipped"));
    skipped
}

pub fn outcome() -> Result<(StatusCode, &'static str), StatusCode> {
    Ok((StatusCode::NO_CONTENT, "skipped"))
}

pub fn app() -> Router {
    Router::new().route("/items", get(remove))
}

async fn remove(id: Option<String>) -> Result<(StatusCode, &'static str), StatusCode> {
    if id.is_none() {
        return Ok((StatusCode::NO_CONTENT, "nothing to remove"));
    }
    let count = || (StatusCode::NO_CONTENT, "internal");
    count();
    Ok((StatusCode::OK, "removed"))
}
