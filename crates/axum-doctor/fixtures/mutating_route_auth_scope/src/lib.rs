use axum::{
    extract::FromRequestParts,
    http::{request::Parts, StatusCode},
    middleware::{from_fn, Next},
    routing::{get, post},
    Router,
};

pub fn marked_route_first() -> Router {
    Router::new()
        .route("/first/session", post(CurrentUser::refresh))
        .route("/first/unprotected", post(remove))
}

pub fn marked_route_last() -> Router {
    Router::new()
        .route("/last/unprotected", post(remove))
        .route("/last/session", post(CurrentUser::refresh))
}

pub fn router_layer() -> Router {
    Router::new()
        .route("/layer/protected", post(remove))
        .layer(from_fn(auth_layer))
        .route("/layer/unprotected", post(remove))
}

pub fn route_layer() -> Router {
    Router::new()
        .route("/route-layer/protected", post(remove))
        .route_layer(from_fn(auth_layer))
        .route("/route-layer/unprotected", post(remove))
}

pub fn layer_around_nested_router() -> Router {
    let items = Router::new().route("/protected", post(remove));
    Router::new()
        .nest("/nested", items)
        .layer(from_fn(auth_layer))
}

pub fn method_layer() -> Router {
    Router::new().route(
        "/method-layer/post-protected",
        post(remove).layer(from_fn(auth_layer)).delete(remove),
    )
}

pub fn method_route_layer() -> Router {
    Router::new().route(
        "/method-route-layer/post-protected",
        post(remove).route_layer(from_fn(auth_layer)).delete(remove),
    )
}

pub fn marked_sibling_method() -> Router {
    Router::new().route(
        "/sibling/post-unprotected",
        get(CurrentUser::show).post(remove),
    )
}

pub fn method_router_helper() -> Router {
    Router::new().route("/helper/unprotected", helpers::post())
}

pub fn marker_in_path() -> Router {
    Router::new().route("/auth_layer", post(remove))
}

pub fn non_ascii_path() -> Router {
    Router::new().route("/ユーザーの設定を変更する", post(CurrentUser::refresh))
}

mod helpers {
    use axum::routing::MethodRouter;

    pub fn post() -> MethodRouter {
        axum::routing::post(super::remove)
    }
}

pub struct CurrentUser;

impl CurrentUser {
    async fn show(self) -> StatusCode {
        StatusCode::OK
    }

    async fn refresh(self) -> StatusCode {
        StatusCode::NO_CONTENT
    }
}

impl<S: Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = StatusCode;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn auth_layer(_: axum::extract::Request, _: Next) -> StatusCode {
    StatusCode::UNAUTHORIZED
}

async fn remove() -> StatusCode {
    StatusCode::NO_CONTENT
}
