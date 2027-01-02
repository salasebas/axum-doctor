use actix_behavior::{answer, ask, assert_hidden, Earlier};
use actix_web::{http::Method, test::TestRequest, web, App};

async fn first() -> &'static str {
    "first"
}

async fn second() -> &'static str {
    "second"
}

#[actix_web::test]
async fn colon_matches_only_the_literal_text() {
    let app = || App::new().route("/users/:id", web::get().to(first));

    assert_eq!(ask(app(), Method::GET, "/users/7").await, answer(404, ""));
    assert_eq!(
        ask(app(), Method::GET, "/users/:id").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn trailing_star_matches_neither_files_nor_itself() {
    for path in ["/files/a", "/files/", "/files", "/files/*", "/"] {
        assert_eq!(
            ask(
                App::new().route("/files/*", web::get().to(first)),
                Method::GET,
                path
            )
            .await,
            answer(404, ""),
            "{path}"
        );
    }
}

#[actix_web::test]
async fn trailing_star_inside_a_scope_answers_only_the_path_of_the_scope() {
    let app = || App::new().service(web::scope("/api").route("/files/*", web::get().to(first)));

    assert_eq!(ask(app(), Method::GET, "/api").await, answer(200, "first"));
    for path in [
        "/api/",
        "/api/files",
        "/api/files/",
        "/api/files/a",
        "/api/files/*",
    ] {
        assert_eq!(
            ask(app(), Method::GET, path).await,
            answer(404, ""),
            "{path}"
        );
    }
}

#[actix_web::test]
async fn trailing_star_inside_a_scope_hides_a_later_route_for_the_scope_itself() {
    assert_hidden(
        |earlier| {
            App::new().service(
                earlier
                    .add(web::scope("/api"), |scope| {
                        scope.route("/files/*", web::get().to(first))
                    })
                    .route("", web::get().to(second)),
            )
        },
        || TestRequest::get().uri("/api"),
        answer(200, "first"),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn text_between_the_last_capture_and_a_trailing_star_is_dropped() {
    let app = || App::new().route("/users/{id}/*", web::get().to(first));

    assert_eq!(
        ask(app(), Method::GET, "/users/7/posts").await,
        answer(404, "")
    );
    assert_eq!(
        ask(app(), Method::GET, "/users/7").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn star_inside_a_path_is_literal() {
    let app = || App::new().route("/files/*/raw", web::get().to(first));

    assert_eq!(
        ask(app(), Method::GET, "/files/a/raw").await,
        answer(404, "")
    );
    assert_eq!(
        ask(app(), Method::GET, "/files/*/raw").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn colon_scope_answers_only_the_literal_prefix() {
    let app = || App::new().service(web::scope("/:tenant").route("/x", web::get().to(first)));

    assert_eq!(ask(app(), Method::GET, "/acme/x").await, answer(404, ""));
    assert_eq!(
        ask(app(), Method::GET, "/:tenant/x").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn scope_with_a_trailing_star_takes_every_request() {
    let app = |earlier: Earlier| {
        earlier
            .add(App::new(), |app| {
                app.service(web::scope("/files/*").route("/x", web::get().to(first)))
            })
            .route("/health", web::get().to(second))
    };

    assert_hidden(
        app,
        || TestRequest::get().uri("/health"),
        answer(404, ""),
        "second",
    )
    .await;
    assert_eq!(
        ask(app(Earlier::Registered), Method::GET, "/x").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn actix_syntax_matches() {
    assert_eq!(
        ask(
            App::new().route("/users/{id}", web::get().to(first)),
            Method::GET,
            "/users/7"
        )
        .await,
        answer(200, "first")
    );
    assert_eq!(
        ask(
            App::new().route("/files/{tail:.*}", web::get().to(first)),
            Method::GET,
            "/files/a/b"
        )
        .await,
        answer(200, "first")
    );
}
