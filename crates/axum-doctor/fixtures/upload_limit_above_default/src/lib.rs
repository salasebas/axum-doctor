use axum::{
    extract::{DefaultBodyLimit, Multipart},
    http::StatusCode,
    routing::post,
    Router,
};

const MAX_UPLOAD: usize = 20 * 1024 * 1024;

pub fn rejected_early() -> Router {
    Router::new().route("/videos", post(upload))
}

pub fn raised() -> Router {
    Router::new()
        .route("/files", post(upload))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD + 64 * 1024))
}

async fn upload(mut form: Multipart) -> Result<StatusCode, StatusCode> {
    while let Some(field) = form.next_field().await.map_err(|error| error.status())? {
        let data = field.bytes().await.map_err(|error| error.status())?;
        if data.len() > MAX_UPLOAD {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
    }
    Ok(StatusCode::CREATED)
}
