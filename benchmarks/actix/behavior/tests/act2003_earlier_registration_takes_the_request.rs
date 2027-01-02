use actix_behavior::{answer, ask, send};
use actix_files::Files;
use actix_web::{
    get, guard, http::Method, post, put, route, routes, scope, services, test::TestRequest, web,
    App,
};

async fn first() -> &'static str {
    "first"
}

async fn second() -> &'static str {
    "second"
}

#[actix_web::test]
async fn capture_hides_later_literal_with_the_same_method() {
    let app = App::new()
        .route("/u/{id}", web::get().to(first))
        .route("/u/me", web::get().to(second));

    assert_eq!(ask(app, Method::GET, "/u/me").await, answer(200, "first"));
}

#[actix_web::test]
async fn first_of_two_get_handlers_always_answers() {
    #[get("/m")]
    async fn one() -> &'static str {
        "first"
    }
    #[get("/m")]
    async fn two() -> &'static str {
        "second"
    }

    let app = App::new().service(one).service(two);

    assert_eq!(ask(app, Method::GET, "/m").await, answer(200, "first"));
}

#[actix_web::test]
async fn resource_with_get_hides_the_same_resource_with_post() {
    let app = App::new()
        .service(web::resource("/r").route(web::get().to(first)))
        .service(web::resource("/r").route(web::post().to(second)));

    assert_eq!(ask(app, Method::POST, "/r").await, answer(405, ""));
}

#[actix_web::test]
async fn resource_hides_a_later_app_route_with_another_method() {
    let resource_first = App::new()
        .service(web::resource("/r").route(web::put().to(first)))
        .route("/r", web::delete().to(second));
    let route_first = App::new()
        .route("/r", web::delete().to(second))
        .service(web::resource("/r").route(web::put().to(first)));

    assert_eq!(
        ask(resource_first, Method::DELETE, "/r").await,
        answer(405, "")
    );
    assert_eq!(
        ask(route_first, Method::PUT, "/r").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn first_scope_hides_a_second_scope_with_the_same_prefix() {
    let app = App::new()
        .service(web::scope("/s").route("/a", web::get().to(first)))
        .service(web::scope("/s").route("/b", web::get().to(second)));

    assert_eq!(ask(app, Method::GET, "/s/b").await, answer(404, ""));
}

#[actix_web::test]
async fn shorter_scope_hides_a_later_longer_scope() {
    let app = App::new()
        .service(web::scope("/api").route("/x", web::get().to(first)))
        .service(web::scope("/api/v1").route("/y", web::get().to(second)));

    assert_eq!(ask(app, Method::GET, "/api/v1/y").await, answer(404, ""));
}

#[actix_web::test]
async fn empty_scope_hides_every_later_route() {
    let app = App::new()
        .service(web::scope("").route("/x", web::get().to(first)))
        .route("/y", web::get().to(second));

    assert_eq!(ask(app, Method::GET, "/y").await, answer(404, ""));
}

#[actix_web::test]
async fn app_routes_share_a_path_with_different_methods() {
    let app = App::new()
        .route("/r", web::get().to(first))
        .route("/r", web::post().to(second));

    assert_eq!(ask(app, Method::POST, "/r").await, answer(200, "second"));
}

#[actix_web::test]
async fn macro_handlers_share_a_path_with_different_methods() {
    #[get("/m")]
    async fn read() -> &'static str {
        "first"
    }
    #[post("/m")]
    async fn write() -> &'static str {
        "second"
    }

    let app = App::new().service(read).service(write);

    assert_eq!(ask(app, Method::POST, "/m").await, answer(200, "second"));
}

#[actix_web::test]
async fn literal_before_capture_answers_its_own_path() {
    let app = App::new()
        .route("/u/me", web::get().to(first))
        .route("/u/{id}", web::get().to(second));

    assert_eq!(ask(app, Method::GET, "/u/me").await, answer(200, "first"));
}

#[actix_web::test]
async fn digit_capture_does_not_take_a_later_word() {
    let app = App::new()
        .route(r"/u/{id:\d+}", web::get().to(first))
        .route("/u/me", web::get().to(second));

    assert_eq!(ask(app, Method::GET, "/u/me").await, answer(200, "second"));
}

#[get("/m")]
async fn get_m() -> &'static str {
    "get"
}

#[post("/m")]
async fn post_m() -> &'static str {
    "post"
}

#[put("/m")]
async fn put_m() -> &'static str {
    "put"
}

#[route("/m", method = "GET", method = "POST")]
async fn get_or_post_m() -> &'static str {
    "get or post"
}

#[routes]
#[get("/a")]
#[post("/b")]
async fn get_a_or_post_b() -> &'static str {
    "routes"
}

#[actix_web::test]
async fn resource_guard_lets_another_method_reach_the_next_resource() {
    let app = App::new()
        .service(web::resource("/r").guard(guard::Get()).to(first))
        .service(web::resource("/r").guard(guard::Post()).to(second));

    assert_eq!(ask(app, Method::POST, "/r").await, answer(200, "second"));
}

#[actix_web::test]
async fn resource_guard_that_passes_hides_later_routes_of_the_same_request() {
    let app = App::new()
        .service(web::resource("/r").guard(guard::Get()).to(first))
        .route("/r", web::get().to(second));

    assert_eq!(ask(app, Method::GET, "/r").await, answer(200, "first"));
}

#[actix_web::test]
async fn resource_without_a_handler_for_the_method_hides_a_macro_handler() {
    let app = App::new()
        .service(web::resource("/m").route(web::get().to(first)))
        .service(post_m);

    assert_eq!(ask(app, Method::POST, "/m").await, answer(405, ""));
}

#[actix_web::test]
async fn macro_handler_does_not_hide_a_resource_with_another_method() {
    let app = App::new()
        .service(get_m)
        .service(web::resource("/m").route(web::post().to(second)));

    assert_eq!(ask(app, Method::POST, "/m").await, answer(200, "second"));
}

#[actix_web::test]
async fn route_macro_hides_later_handlers_only_for_its_methods() {
    let app = || {
        App::new()
            .service(get_or_post_m)
            .service(post_m)
            .service(put_m)
    };

    assert_eq!(
        ask(app(), Method::POST, "/m").await,
        answer(200, "get or post")
    );
    assert_eq!(ask(app(), Method::PUT, "/m").await, answer(200, "put"));
}

#[actix_web::test]
async fn routes_macro_registers_each_pair_of_path_and_method() {
    let app = || {
        App::new()
            .service(get_a_or_post_b)
            .route("/a", web::get().to(second))
            .route("/a", web::post().to(second))
    };

    assert_eq!(ask(app(), Method::GET, "/a").await, answer(200, "routes"));
    assert_eq!(ask(app(), Method::POST, "/b").await, answer(200, "routes"));
    assert_eq!(ask(app(), Method::POST, "/a").await, answer(200, "second"));
}

#[actix_web::test]
async fn route_without_a_method_hides_every_later_method() {
    let app = App::new()
        .route("/r", web::to(first))
        .route("/r", web::delete().to(second));

    assert_eq!(ask(app, Method::DELETE, "/r").await, answer(200, "first"));
}

#[actix_web::test]
async fn route_guard_moves_to_the_resource_only_through_app_route() {
    let guarded = || web::get().guard(guard::Header("x-version", "2")).to(first);
    let moved = App::new()
        .route("/r", guarded())
        .route("/r", web::get().to(second));
    let kept = App::new()
        .service(web::resource("/r").route(guarded()))
        .route("/r", web::get().to(second));

    assert_eq!(ask(moved, Method::GET, "/r").await, answer(200, "second"));
    assert_eq!(ask(kept, Method::GET, "/r").await, answer(405, ""));
}

#[actix_web::test]
async fn first_matching_route_inside_a_resource_answers() {
    let app = App::new().service(
        web::resource("/r")
            .route(web::get().to(first))
            .route(web::get().to(second)),
    );

    assert_eq!(ask(app, Method::GET, "/r").await, answer(200, "first"));
}

#[actix_web::test]
async fn scope_guard_that_fails_lets_the_next_scope_answer() {
    let app = || {
        App::new()
            .service(
                web::scope("/s")
                    .guard(guard::Header("x-version", "1"))
                    .route("/a", web::get().to(first)),
            )
            .service(web::scope("/s").route("/b", web::get().to(second)))
    };
    let versioned = TestRequest::get()
        .uri("/s/b")
        .insert_header(("x-version", "1"));

    assert_eq!(ask(app(), Method::GET, "/s/b").await, answer(200, "second"));
    assert_eq!(send(app(), versioned).await, answer(404, ""));
}

#[actix_web::test]
async fn get_route_does_not_answer_or_hide_head() {
    let alone = App::new().route("/r", web::get().to(first));
    let followed = App::new()
        .route("/r", web::get().to(first))
        .route("/r", web::head().to(second));

    assert_eq!(ask(alone, Method::HEAD, "/r").await.status, 405);
    assert_eq!(ask(followed, Method::HEAD, "/r").await.status, 200);
}

async fn fallback() -> &'static str {
    "fallback"
}

async fn app_fallback() -> &'static str {
    "app fallback"
}

#[scope("/s")]
mod one {
    use actix_web::get;

    #[get("/a")]
    pub async fn a() -> &'static str {
        "first"
    }
}

#[scope("/s")]
mod two {
    use actix_web::get;

    #[get("/b")]
    pub async fn b() -> &'static str {
        "second"
    }

    #[actix_web::get("/c")]
    pub async fn c() -> &'static str {
        "without prefix"
    }
}

#[actix_web::test]
async fn scope_macro_only_joins_paths_so_it_hides_nothing() {
    let app = App::new().service(one::a).service(two::b);

    assert_eq!(ask(app, Method::GET, "/s/b").await, answer(200, "second"));
}

#[actix_web::test]
async fn scope_macro_skips_handlers_whose_attribute_has_a_path() {
    let app = || App::new().service(two::c);

    assert_eq!(ask(app(), Method::GET, "/s/c").await, answer(404, ""));
    assert_eq!(
        ask(app(), Method::GET, "/c").await,
        answer(200, "without prefix")
    );
}

#[actix_web::test]
async fn configure_functions_share_one_order() {
    fn users(config: &mut web::ServiceConfig) {
        config.route("/same", web::get().to(first));
    }
    fn admins(config: &mut web::ServiceConfig) {
        config.route("/same", web::get().to(second));
    }
    let users_first = App::new().configure(users).configure(admins);
    let admins_first = App::new().configure(admins).configure(users);

    assert_eq!(
        ask(users_first, Method::GET, "/same").await,
        answer(200, "first")
    );
    assert_eq!(
        ask(admins_first, Method::GET, "/same").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn configure_inside_a_scope_adds_to_that_scope() {
    fn users(config: &mut web::ServiceConfig) {
        config.route("/a", web::get().to(first));
    }
    fn admins(config: &mut web::ServiceConfig) {
        config.route("/b", web::get().to(second));
    }
    let app = App::new().service(web::scope("/s").configure(users).configure(admins));

    assert_eq!(ask(app, Method::GET, "/s/b").await, answer(200, "second"));
}

#[actix_web::test]
async fn scope_default_service_does_not_return_to_later_services() {
    let app = App::new()
        .service(
            web::scope("/s")
                .route("/a", web::get().to(first))
                .default_service(web::to(fallback)),
        )
        .route("/s/b", web::get().to(second));

    assert_eq!(ask(app, Method::GET, "/s/b").await, answer(200, "fallback"));
}

#[actix_web::test]
async fn app_default_service_answers_inside_a_scope_and_hides_nothing() {
    let app = || {
        App::new()
            .default_service(web::to(app_fallback))
            .service(web::scope("/s").route("/a", web::get().to(first)))
            .route("/b", web::get().to(second))
    };

    assert_eq!(
        ask(app(), Method::GET, "/s/missing").await,
        answer(200, "app fallback")
    );
    assert_eq!(ask(app(), Method::GET, "/b").await, answer(200, "second"));
}

#[actix_web::test]
async fn nested_scope_uses_the_app_default_instead_of_its_parent_default() {
    let app = App::new().default_service(web::to(app_fallback)).service(
        web::scope("/outer")
            .default_service(web::to(fallback))
            .service(web::scope("/inner").route("/a", web::get().to(first))),
    );

    assert_eq!(
        ask(app, Method::GET, "/outer/inner/missing").await,
        answer(200, "app fallback")
    );
}

#[actix_web::test]
async fn last_default_service_wins() {
    let app = App::new()
        .default_service(web::to(first))
        .default_service(web::to(second));

    assert_eq!(
        ask(app, Method::GET, "/missing").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn earlier_resource_hides_part_of_a_nested_scope() {
    let app = || {
        App::new().service(
            web::scope("/api")
                .service(web::resource("/v1/{name}").to(first))
                .service(
                    web::scope("/v1")
                        .route("/users", web::get().to(second))
                        .route("/users/{id}", web::get().to(second)),
                ),
        )
    };

    assert_eq!(
        ask(app(), Method::GET, "/api/v1/users").await,
        answer(200, "first")
    );
    assert_eq!(
        ask(app(), Method::GET, "/api/v1/users/7").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn scope_prefix_ends_at_a_segment_boundary() {
    let literal = App::new()
        .service(web::scope("/api").route("/x", web::get().to(first)))
        .route("/apiary", web::get().to(second));
    let capture = App::new()
        .service(web::scope("/{tenant}").route("/x", web::get().to(first)))
        .route("/apiary/y", web::get().to(second));

    assert_eq!(
        ask(literal, Method::GET, "/apiary").await,
        answer(200, "second")
    );
    assert_eq!(
        ask(capture, Method::GET, "/apiary/y").await,
        answer(404, "")
    );
}

#[actix_web::test]
async fn slash_scope_matches_only_the_root_path() {
    let app = || {
        App::new()
            .service(web::scope("/").route("/x", web::get().to(first)))
            .route("/x", web::get().to(second))
            .route("/", web::get().to(second))
    };

    assert_eq!(ask(app(), Method::GET, "/x").await, answer(200, "second"));
    assert_eq!(ask(app(), Method::GET, "/").await, answer(404, ""));
    assert_eq!(ask(app(), Method::GET, "//x").await, answer(200, "first"));
}

#[actix_web::test]
async fn scope_with_a_trailing_slash_needs_two_slashes() {
    let app = || App::new().service(web::scope("/api/").route("/x", web::get().to(first)));

    assert_eq!(ask(app(), Method::GET, "/api/x").await, answer(404, ""));
    assert_eq!(
        ask(app(), Method::GET, "/api//x").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn missing_leading_slashes_are_added() {
    let app = App::new().service(web::scope("api").route("x", web::get().to(first)));

    assert_eq!(ask(app, Method::GET, "/api/x").await, answer(200, "first"));
}

#[actix_web::test]
async fn empty_path_matches_the_prefix_and_slash_matches_the_prefix_with_a_slash() {
    let empty = || App::new().service(web::scope("/api").route("", web::get().to(first)));
    let slash = || App::new().service(web::scope("/api").route("/", web::get().to(first)));

    assert_eq!(
        ask(empty(), Method::GET, "/api").await,
        answer(200, "first")
    );
    assert_eq!(ask(empty(), Method::GET, "/api/").await, answer(404, ""));
    assert_eq!(ask(slash(), Method::GET, "/api").await, answer(404, ""));
    assert_eq!(
        ask(slash(), Method::GET, "/api/").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn grouped_services_keep_their_order() {
    let tuple = App::new().service(services![
        web::resource("/r").route(web::get().to(first)),
        web::resource("/r").route(web::post().to(second)),
    ]);
    let list = App::new().service(vec![
        web::resource("/r").route(web::get().to(first)),
        web::resource("/r").route(web::post().to(second)),
    ]);

    assert_eq!(ask(tuple, Method::POST, "/r").await, answer(405, ""));
    assert_eq!(ask(list, Method::POST, "/r").await, answer(405, ""));
}

#[actix_web::test]
async fn capture_name_does_not_matter() {
    let app = App::new()
        .route("/u/{id}", web::get().to(first))
        .route("/u/{name}", web::get().to(second));

    assert_eq!(ask(app, Method::GET, "/u/7").await, answer(200, "first"));
}

#[actix_web::test]
async fn trailing_slash_is_a_different_path() {
    let app = || {
        App::new()
            .route("/a", web::get().to(first))
            .route("/a/", web::get().to(second))
    };

    assert_eq!(ask(app(), Method::GET, "/a").await, answer(200, "first"));
    assert_eq!(ask(app(), Method::GET, "/a/").await, answer(200, "second"));
}

#[actix_web::test]
async fn capture_needs_at_least_one_character_and_no_slash() {
    let app = || {
        App::new()
            .route("/u/{id}", web::get().to(first))
            .route("/u/", web::get().to(second))
            .route("/u/7/posts", web::get().to(second))
    };

    assert_eq!(ask(app(), Method::GET, "/u/").await, answer(200, "second"));
    assert_eq!(
        ask(app(), Method::GET, "/u/7/posts").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn both_tail_forms_hide_everything_below_them() {
    for pattern in ["/files/{tail:.*}", "/files/{tail}*"] {
        let app = || {
            App::new()
                .route(pattern, web::get().to(first))
                .route("/files", web::get().to(second))
                .route("/files/", web::get().to(second))
                .route("/files/a/b", web::get().to(second))
        };

        assert_eq!(
            ask(app(), Method::GET, "/files/a/b").await,
            answer(200, "first"),
            "{pattern}"
        );
        assert_eq!(
            ask(app(), Method::GET, "/files/").await,
            answer(200, "first"),
            "{pattern}"
        );
        assert_eq!(
            ask(app(), Method::GET, "/files").await,
            answer(200, "second"),
            "{pattern}"
        );
    }
}

#[actix_web::test]
async fn resource_with_several_patterns_hides_each_of_them() {
    let app = || {
        App::new()
            .service(web::resource(["/a", "/b/{id}"]).to(first))
            .route("/b/me", web::get().to(second))
            .route("/c", web::get().to(second))
    };

    assert_eq!(ask(app(), Method::GET, "/b/me").await, answer(200, "first"));
    assert_eq!(ask(app(), Method::GET, "/c").await, answer(200, "second"));
}

#[actix_web::test]
async fn request_path_is_decoded_before_matching() {
    let app = || {
        App::new()
            .route("/a%20b", web::get().to(first))
            .route("/a b", web::get().to(second))
    };

    assert_eq!(
        ask(app(), Method::GET, "/a%20b").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn encoded_slash_stays_inside_one_capture() {
    let app = App::new()
        .route("/u/{id}", web::get().to(first))
        .route("/u/a/b", web::get().to(second));

    assert_eq!(
        ask(app, Method::GET, "/u/a%2Fb").await,
        answer(200, "first")
    );
}

#[actix_web::test]
async fn redirect_hides_every_method_of_its_path() {
    let app = App::new()
        .service(web::redirect("/old", "/new"))
        .route("/old", web::post().to(second));

    assert_eq!(ask(app, Method::POST, "/old").await.status, 307);
}

#[actix_web::test]
async fn files_at_the_root_hide_every_later_route() {
    let directory = env!("CARGO_MANIFEST_DIR");
    let files_first = || {
        App::new()
            .service(Files::new("/", directory))
            .route("/health", web::get().to(second))
            .route("/health", web::post().to(second))
    };
    let files_last = App::new()
        .route("/health", web::get().to(second))
        .service(Files::new("/", directory));

    assert_eq!(ask(files_first(), Method::GET, "/health").await.status, 404);
    assert_eq!(
        ask(files_first(), Method::POST, "/health").await.status,
        405
    );
    assert_eq!(
        ask(files_last, Method::GET, "/health").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn files_inside_a_scope_need_their_leading_slash() {
    let directory = env!("CARGO_MANIFEST_DIR");
    let status = |mount: &'static str| {
        let app = App::new().service(web::scope("/s").service(Files::new(mount, directory)));
        async move { ask(app, Method::GET, "/s/static/Cargo.toml").await.status }
    };

    assert_eq!(status("/static").await, 200);
    assert_eq!(status("static").await, 404);
}
