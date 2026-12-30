use axum::{
    extract::{FromRequestParts, Request},
    http::{request::Parts, StatusCode},
    middleware::{from_fn, Next},
    routing::post,
    Json, Router,
};

macro_rules! login_required {
    () => {
        from_fn(reject)
    };
}

pub fn text_that_is_not_a_marker() -> Router {
    Router::new()
        .route("/author", post(create_author))
        .route("/comment", post(commented))
        .route("/doc-comment", post(documented))
        .route("/string", post(text))
        .route("/error-type", post(fallible))
        .route("/test-only", post(checked_in_tests))
        .route("/plain", post(plain))
}

pub fn logging_layer() -> Router {
    Router::new()
        .route("/logging-layer", post(plain))
        .layer(from_fn(|request: Request, next: Next| async move {
            // auth_layer runs elsewhere
            let _present = request.headers().contains_key("Authorization");
            next.run(request).await
        }))
}

pub fn named_markers() -> Router {
    Router::new()
        .route("/extractor", post(update_profile))
        .route("/macro", post(audited))
}

pub fn named_layer() -> Router {
    Router::new()
        .route("/closure-layer", post(plain))
        .layer(from_fn(
            |user: AuthUser, request: Request, next: Next| async move {
                let _user = user;
                next.run(request).await
            },
        ))
}

pub fn macro_layer() -> Router {
    Router::new()
        .route("/macro-layer", post(plain))
        .route_layer(login_required!())
}

async fn reject(_: Request, _: Next) -> StatusCode {
    StatusCode::UNAUTHORIZED
}

struct AuthorInput;

struct AuthError;

async fn create_author(Json(_): Json<String>) {
    let _ = AuthorInput;
}

async fn commented() {
    /* TODO: require CurrentUser */
}

/// Does not take a CurrentUser.
async fn documented() {}

async fn text() -> &'static str {
    "Authentication is not required, not even Auth"
}

async fn fallible() -> StatusCode {
    let AuthError = AuthError;
    StatusCode::NO_CONTENT
}

async fn checked_in_tests() {
    #[cfg(test)]
    let _ = AuthUser;
}

async fn plain() {}

async fn update_profile(_user: AuthUser, Json(_): Json<String>) {}

async fn audited(request: Request) {
    assert!(AuthUser::is_present(&request));
}

pub struct AuthUser;

impl AuthUser {
    fn is_present(request: &Request) -> bool {
        request.extensions().get::<()>().is_some()
    }
}

impl<S: Sync> FromRequestParts<S> for AuthUser {
    type Rejection = StatusCode;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Err(StatusCode::UNAUTHORIZED)
    }
}
