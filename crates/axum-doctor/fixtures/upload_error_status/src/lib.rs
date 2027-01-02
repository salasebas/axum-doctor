use axum::{extract::Multipart, http::StatusCode, routing::post, Router};

pub fn router() -> Router {
    Router::new()
        .route("/hidden", post(hidden))
        .route("/reported", post(reported))
}

async fn hidden(mut form: Multipart) -> Result<StatusCode, (StatusCode, String)> {
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))?
    {
        drop(field);
    }
    Ok(StatusCode::CREATED)
}

async fn reported(mut form: Multipart) -> Result<StatusCode, (StatusCode, String)> {
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|error| (error.status(), error.body_text()))?
    {
        drop(field);
    }
    Ok(StatusCode::CREATED)
}
