use actix_cors::Cors;
use actix_web::{
    body::{BoxBody, MessageBody},
    dev::{ServiceFactory, ServiceRequest, ServiceResponse},
    error::ErrorUnauthorized,
    http::{
        header::{
            ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
            ACCESS_CONTROL_REQUEST_METHOD, AUTHORIZATION, ORIGIN,
        },
        Method, StatusCode,
    },
    middleware::{from_fn, Logger, Next},
    test::{init_service, try_call_service, TestRequest},
    web, App, Error, HttpResponse,
};

const SITE: &str = "https://site.example";

fn cors() -> Cors {
    Cors::default()
        .allowed_origin(SITE)
        .allowed_methods(["GET"])
        .allowed_header(AUTHORIZATION)
}

async fn hello() -> &'static str {
    "hello"
}

async fn answers_401(
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> Result<ServiceResponse<BoxBody>, Error> {
    if request.headers().contains_key(AUTHORIZATION) {
        return Ok(next.call(request).await?.map_into_boxed_body());
    }
    Ok(request.into_response(HttpResponse::Unauthorized().finish()))
}

async fn fails_with_401(
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> Result<ServiceResponse<BoxBody>, Error> {
    if request.headers().contains_key(AUTHORIZATION) {
        return Ok(next.call(request).await?.map_into_boxed_body());
    }
    Err(ErrorUnauthorized("no token"))
}

async fn turns_errors_into_their_response(
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> Result<ServiceResponse<BoxBody>, Error> {
    let original = request.request().clone();
    match next.call(request).await {
        Ok(response) => Ok(response.map_into_boxed_body()),
        Err(error) => Ok(ServiceResponse::new(original, error.error_response())),
    }
}

async fn replaces_errors(
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> Result<ServiceResponse<impl MessageBody>, Error> {
    next.call(request)
        .await
        .map_err(|_| ErrorUnauthorized("replaced"))
}

fn request() -> TestRequest {
    TestRequest::get().uri("/").insert_header((ORIGIN, SITE))
}

fn preflight() -> TestRequest {
    TestRequest::default()
        .method(Method::OPTIONS)
        .uri("/")
        .insert_header((ORIGIN, SITE))
        .insert_header((ACCESS_CONTROL_REQUEST_METHOD, "GET"))
}

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    status: StatusCode,
    browser_can_read_it: bool,
}

const READABLE_401: Seen = Seen {
    status: StatusCode::UNAUTHORIZED,
    browser_can_read_it: true,
};
const HIDDEN_401: Seen = Seen {
    status: StatusCode::UNAUTHORIZED,
    browser_can_read_it: false,
};
const READABLE_200: Seen = Seen {
    status: StatusCode::OK,
    browser_can_read_it: true,
};

async fn response<T, B>(app: App<T>, request: TestRequest) -> HttpResponse
where
    T: ServiceFactory<
            ServiceRequest,
            Config = (),
            Response = ServiceResponse<B>,
            Error = Error,
            InitError = (),
        > + 'static,
    B: MessageBody + 'static,
{
    let service = init_service(app).await;
    match try_call_service(&service, request.to_request()).await {
        Ok(response) => response.into_parts().1.map_into_boxed_body(),
        Err(error) => error.error_response(),
    }
}

async fn see<T, B>(app: App<T>, request: TestRequest) -> Seen
where
    T: ServiceFactory<
            ServiceRequest,
            Config = (),
            Response = ServiceResponse<B>,
            Error = Error,
            InitError = (),
        > + 'static,
    B: MessageBody + 'static,
{
    let response = response(app, request).await;
    Seen {
        status: response.status(),
        browser_can_read_it: response
            .headers()
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_some_and(|origin| origin == SITE),
    }
}

#[actix_web::test]
async fn the_last_wrap_is_outside_so_its_answer_has_no_cors_headers() {
    let gate_outside = App::new()
        .route("/", web::get().to(hello))
        .wrap(cors())
        .wrap(from_fn(answers_401));
    let gate_inside = App::new()
        .route("/", web::get().to(hello))
        .wrap(from_fn(answers_401))
        .wrap(cors());

    assert_eq!(see(gate_outside, request()).await, HIDDEN_401);
    assert_eq!(see(gate_inside, request()).await, READABLE_401);
}

#[actix_web::test]
async fn outer_middleware_that_passes_the_request_on_keeps_the_headers() {
    let app = App::new()
        .route("/", web::get().to(hello))
        .wrap(cors())
        .wrap(from_fn(answers_401));
    let allowed = request().insert_header((AUTHORIZATION, "Bearer token"));

    assert_eq!(see(app, allowed).await, READABLE_200);
}

#[actix_web::test]
async fn outer_middleware_rejects_the_preflight_that_cors_would_answer() {
    let gate_outside = App::new()
        .route("/", web::get().to(hello))
        .wrap(cors())
        .wrap(from_fn(answers_401));
    let gate_inside = App::new()
        .route("/", web::get().to(hello))
        .wrap(from_fn(answers_401))
        .wrap(cors());

    assert_eq!(see(gate_outside, preflight()).await, HIDDEN_401);

    let answered = response(gate_inside, preflight()).await;
    assert_eq!(answered.status(), StatusCode::OK);
    assert_eq!(
        answered.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
        SITE
    );
    assert_eq!(
        answered
            .headers()
            .get(ACCESS_CONTROL_ALLOW_METHODS)
            .unwrap(),
        "GET"
    );
}

#[actix_web::test]
async fn outer_logger_keeps_the_headers() {
    let app = || {
        App::new()
            .route("/", web::get().to(hello))
            .wrap(cors())
            .wrap(Logger::default())
    };

    assert_eq!(see(app(), request()).await, READABLE_200);
    assert_eq!(see(app(), preflight()).await, READABLE_200);
}

#[actix_web::test]
async fn cors_on_a_scope_does_not_cover_an_answer_from_the_app() {
    let app = App::new()
        .service(web::scope("").wrap(cors()).route("/", web::get().to(hello)))
        .wrap(from_fn(answers_401));

    assert_eq!(see(app, request()).await, HIDDEN_401);
}

#[actix_web::test]
async fn cors_adds_its_headers_to_an_inner_error_but_not_to_an_outer_one() {
    let error_inside = App::new()
        .route("/", web::get().to(hello))
        .wrap(from_fn(fails_with_401))
        .wrap(cors());
    let error_outside = App::new()
        .route("/", web::get().to(hello))
        .wrap(cors())
        .wrap(from_fn(fails_with_401));

    assert_eq!(see(error_inside, request()).await, READABLE_401);
    assert_eq!(see(error_outside, request()).await, HIDDEN_401);
}

#[actix_web::test]
async fn outer_middleware_drops_the_headers_when_it_replaces_an_inner_error() {
    let same_error = App::new()
        .route("/", web::get().to(hello))
        .wrap(from_fn(fails_with_401))
        .wrap(cors())
        .wrap(from_fn(turns_errors_into_their_response));
    let new_error = App::new()
        .route("/", web::get().to(hello))
        .wrap(from_fn(fails_with_401))
        .wrap(cors())
        .wrap(from_fn(replaces_errors));

    assert_eq!(see(same_error, request()).await, READABLE_401);
    assert_eq!(see(new_error, request()).await, HIDDEN_401);
}

#[actix_web::test]
async fn error_from_a_handler_reaches_outer_middleware_as_a_response_with_the_headers() {
    async fn fails() -> Result<&'static str, Error> {
        Err(ErrorUnauthorized("no token"))
    }
    let app = App::new()
        .route("/", web::get().to(fails))
        .wrap(cors())
        .wrap(from_fn(replaces_errors));

    assert_eq!(see(app, request()).await, READABLE_401);
}
