use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts},
    routing::post,
    Router,
};

struct Caller(Option<String>);

impl<S: Sync> FromRequestParts<S> for Caller {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let credentials = parts.headers.get(header::AUTHORIZATION);
        Ok(Self(
            credentials.and_then(|value| value.to_str().ok().map(Into::into)),
        ))
    }
}

fn app() -> Router {
    Router::new().route("/people", post(create))
}

async fn create(_caller: Caller) {}

fn main() {
    let _app = app();
}
