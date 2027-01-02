use std::{panic::AssertUnwindSafe, process::Command};

use actix_cors::{Cors, CorsConfigError};
use actix_web::{
    http::{
        header::{
            ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_ORIGIN,
            ACCESS_CONTROL_REQUEST_METHOD, ORIGIN,
        },
        Method,
    },
    test::{call_service, init_service, TestRequest},
    web, App,
};
use futures_util::FutureExt as _;

async fn starts(cors: Cors) -> bool {
    AssertUnwindSafe(init_service(App::new().wrap(cors)))
        .catch_unwind()
        .await
        .is_ok()
}

fn conflicts(cors: &Cors) -> bool {
    matches!(
        cors.validate(),
        Err(CorsConfigError::CredentialsWithWildcardOrigin)
    )
}

#[actix_web::test]
async fn the_three_options_fail_in_every_order() {
    let any_origin: fn(Cors) -> Cors = Cors::allow_any_origin;
    let wildcard: fn(Cors) -> Cors = Cors::send_wildcard;
    let credentials: fn(Cors) -> Cors = Cors::supports_credentials;

    for (order, [one, two, three]) in [
        [any_origin, wildcard, credentials],
        [any_origin, credentials, wildcard],
        [wildcard, any_origin, credentials],
        [wildcard, credentials, any_origin],
        [credentials, any_origin, wildcard],
        [credentials, wildcard, any_origin],
    ]
    .into_iter()
    .enumerate()
    {
        let cors = three(two(one(Cors::default())));

        assert!(conflicts(&cors), "order {order}: {cors:?}");
        assert!(!starts(cors).await, "order {order}");
    }
}

#[actix_web::test]
async fn other_ways_to_combine_the_three_options_fail_too() {
    for cors in [
        Cors::permissive().send_wildcard(),
        Cors::default()
            .allowed_origin("https://example.com")
            .allow_any_origin()
            .send_wildcard()
            .supports_credentials(),
        Cors::permissive()
            .send_wildcard()
            .allowed_origin_fn(|_, _| true),
    ] {
        assert!(conflicts(&cors), "{cors:?}");
        assert!(!starts(cors).await);
    }
}

#[actix_web::test]
async fn any_two_of_the_options_start() {
    for cors in [
        Cors::default().allow_any_origin().send_wildcard(),
        Cors::default().allow_any_origin().supports_credentials(),
        Cors::default().send_wildcard().supports_credentials(),
        Cors::permissive(),
    ] {
        assert!(starts(cors).await);
    }
}

#[actix_web::test]
async fn explicit_origin_after_any_origin_replaces_it() {
    let cors = Cors::default()
        .allow_any_origin()
        .send_wildcard()
        .supports_credentials()
        .allowed_origin("https://example.com");

    assert!(starts(cors).await);
}

#[actix_web::test]
async fn star_as_an_origin_also_stops_the_server() {
    let cors = Cors::default().allowed_origin("*");

    assert!(matches!(
        cors.validate(),
        Err(CorsConfigError::WildcardOrigin)
    ));
    assert!(!starts(cors).await);
}

#[actix_web::test]
async fn origin_that_is_not_a_uri_also_stops_the_server() {
    assert!(!starts(Cors::default().allowed_origin("https://a b")).await);
}

#[actix_web::test]
async fn conflict_inside_a_scope_also_stops_the_server() {
    let cors = Cors::permissive().send_wildcard();
    let app = App::new().service(web::scope("/api").wrap(cors));

    assert!(AssertUnwindSafe(init_service(app))
        .catch_unwind()
        .await
        .is_err());
}

#[actix_web::test]
async fn permissive_echoes_the_origin_and_allows_credentials() {
    let service = init_service(App::new().wrap(Cors::permissive())).await;
    let request = TestRequest::get().insert_header((ORIGIN, "https://evil.example"));
    let response = call_service(&service, request.to_request()).await;

    assert_eq!(
        response.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
        "https://evil.example"
    );
    assert_eq!(
        response
            .headers()
            .get(ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .unwrap(),
        "true"
    );
}

#[actix_web::test]
async fn wildcard_without_any_origin_starts_and_allows_no_origin() {
    let allowed_origin = |cors: Cors| async move {
        let service = init_service(App::new().wrap(cors)).await;
        let request = TestRequest::get().insert_header((ORIGIN, "https://site.example"));
        call_service(&service, request.to_request())
            .await
            .headers()
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .map(|origin| origin.to_str().unwrap().to_owned())
    };

    assert_eq!(allowed_origin(Cors::default().send_wildcard()).await, None);
    assert_eq!(
        allowed_origin(Cors::default().allow_any_origin().send_wildcard()).await,
        Some("*".to_owned())
    );
}

#[actix_web::test]
async fn wildcard_without_any_origin_rejects_the_preflight() {
    let cors = Cors::default().send_wildcard().allow_any_method();
    let service = init_service(App::new().wrap(cors)).await;
    let request = TestRequest::default()
        .method(Method::OPTIONS)
        .insert_header((ORIGIN, "https://site.example"))
        .insert_header((ACCESS_CONTROL_REQUEST_METHOD, "GET"));
    let response = call_service(&service, request.to_request()).await;

    assert_eq!(response.status(), 400);
    assert!(!response.headers().contains_key(ACCESS_CONTROL_ALLOW_ORIGIN));
}

#[test]
fn process_exits_without_naming_cors_when_no_logger_is_set() {
    let output = Command::new(env!("CARGO_BIN_EXE_serve_with_conflicting_cors"))
        .output()
        .expect("the server program runs");

    let stderr = String::from_utf8_lossy(&output.stderr).to_lowercase();

    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("can not start server service 0"),
        "{stderr}"
    );
    for reason in ["cors", "origin", "credential", "wildcard"] {
        assert!(!stderr.contains(reason), "{stderr}");
    }
}
