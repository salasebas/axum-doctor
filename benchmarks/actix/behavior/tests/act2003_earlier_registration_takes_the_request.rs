use actix_behavior::{answer, ask, assert_hidden, send, Earlier};
use actix_files::Files;
use actix_web::{
    get, guard, http::Method, post, put, route, routes, scope, services, test::TestRequest, web,
    App, Resource,
};

async fn first() -> &'static str {
    "first"
}

async fn second() -> &'static str {
    "second"
}

#[actix_web::test]
async fn capture_hides_later_literal_with_the_same_method() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| app.route("/u/{id}", web::get().to(first)))
                .route("/u/me", web::get().to(second))
        },
        || TestRequest::get().uri("/u/me"),
        answer(200, "first"),
        "second",
    )
    .await;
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

    assert_hidden(
        |earlier| earlier.add(App::new(), |app| app.service(one)).service(two),
        || TestRequest::get().uri("/m"),
        answer(200, "first"),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn resource_with_get_hides_the_same_resource_with_post() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::resource("/r").route(web::get().to(first)))
                })
                .service(web::resource("/r").route(web::post().to(second)))
        },
        || TestRequest::post().uri("/r"),
        answer(405, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn resource_hides_a_later_app_route_with_another_method() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::resource("/r").route(web::put().to(first)))
                })
                .route("/r", web::delete().to(second))
        },
        || TestRequest::delete().uri("/r"),
        answer(405, ""),
        "second",
    )
    .await;

    let route_first = || {
        App::new()
            .route("/r", web::delete().to(second))
            .service(web::resource("/r").route(web::put().to(first)))
    };

    assert_eq!(
        ask(route_first(), Method::PUT, "/r").await,
        answer(200, "first")
    );
    assert_eq!(
        ask(route_first(), Method::DELETE, "/r").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn first_scope_hides_a_second_scope_with_the_same_prefix() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::scope("/s").route("/a", web::get().to(first)))
                })
                .service(web::scope("/s").route("/b", web::get().to(second)))
        },
        || TestRequest::get().uri("/s/b"),
        answer(404, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn shorter_scope_hides_a_later_longer_scope() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::scope("/api").route("/x", web::get().to(first)))
                })
                .service(web::scope("/api/v1").route("/y", web::get().to(second)))
        },
        || TestRequest::get().uri("/api/v1/y"),
        answer(404, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn empty_scope_hides_every_later_route() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::scope("").route("/x", web::get().to(first)))
                })
                .route("/y", web::get().to(second))
        },
        || TestRequest::get().uri("/y"),
        answer(404, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn app_routes_share_a_path_with_different_methods() {
    let app = || {
        App::new()
            .route("/r", web::get().to(first))
            .route("/r", web::post().to(second))
    };

    assert_eq!(ask(app(), Method::POST, "/r").await, answer(200, "second"));
    assert_eq!(ask(app(), Method::GET, "/r").await, answer(200, "first"));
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

    let app = || App::new().service(read).service(write);

    assert_eq!(ask(app(), Method::POST, "/m").await, answer(200, "second"));
    assert_eq!(ask(app(), Method::GET, "/m").await, answer(200, "first"));
}

#[actix_web::test]
async fn literal_before_capture_answers_its_own_path() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| app.route("/u/me", web::get().to(first)))
                .route("/u/{id}", web::get().to(second))
        },
        || TestRequest::get().uri("/u/me"),
        answer(200, "first"),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn digit_capture_does_not_take_a_later_word() {
    let app = || {
        App::new()
            .route(r"/u/{id:\d+}", web::get().to(first))
            .route("/u/me", web::get().to(second))
    };

    assert_eq!(
        ask(app(), Method::GET, "/u/me").await,
        answer(200, "second")
    );
    assert_eq!(ask(app(), Method::GET, "/u/7").await, answer(200, "first"));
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
    let app = || {
        App::new()
            .service(web::resource("/r").guard(guard::Get()).to(first))
            .service(web::resource("/r").guard(guard::Post()).to(second))
    };

    assert_eq!(ask(app(), Method::POST, "/r").await, answer(200, "second"));
    assert_eq!(ask(app(), Method::GET, "/r").await, answer(200, "first"));
}

#[actix_web::test]
async fn resource_guard_that_passes_hides_later_routes_of_the_same_request() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::resource("/r").guard(guard::Get()).to(first))
                })
                .route("/r", web::get().to(second))
        },
        || TestRequest::get().uri("/r"),
        answer(200, "first"),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn resource_without_a_handler_for_the_method_hides_a_macro_handler() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::resource("/m").route(web::get().to(first)))
                })
                .service(post_m)
        },
        || TestRequest::post().uri("/m"),
        answer(405, ""),
        "post",
    )
    .await;
}

#[actix_web::test]
async fn macro_handler_does_not_hide_a_resource_with_another_method() {
    let app = || {
        App::new()
            .service(get_m)
            .service(web::resource("/m").route(web::post().to(second)))
    };

    assert_eq!(ask(app(), Method::POST, "/m").await, answer(200, "second"));
    assert_eq!(ask(app(), Method::GET, "/m").await, answer(200, "get"));
}

#[actix_web::test]
async fn route_macro_hides_later_handlers_only_for_its_methods() {
    let app = |earlier: Earlier| {
        earlier
            .add(App::new(), |app| app.service(get_or_post_m))
            .service(post_m)
            .service(put_m)
    };

    assert_hidden(
        app,
        || TestRequest::post().uri("/m"),
        answer(200, "get or post"),
        "post",
    )
    .await;
    assert_eq!(
        ask(app(Earlier::Registered), Method::PUT, "/m").await,
        answer(200, "put")
    );
}

#[actix_web::test]
async fn routes_macro_registers_each_pair_of_path_and_method() {
    let app = |earlier: Earlier| {
        earlier
            .add(App::new(), |app| app.service(get_a_or_post_b))
            .route("/a", web::get().to(second))
            .route("/a", web::post().to(second))
    };

    assert_hidden(
        app,
        || TestRequest::get().uri("/a"),
        answer(200, "routes"),
        "second",
    )
    .await;
    assert_eq!(
        ask(app(Earlier::Registered), Method::POST, "/b").await,
        answer(200, "routes")
    );
    assert_eq!(
        ask(app(Earlier::Registered), Method::POST, "/a").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn route_without_a_method_hides_every_later_method() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| app.route("/r", web::to(first)))
                .route("/r", web::delete().to(second))
        },
        || TestRequest::delete().uri("/r"),
        answer(200, "first"),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn route_guard_moves_to_the_resource_only_through_app_route() {
    let guarded = || web::get().guard(guard::Header("x-version", "2")).to(first);
    let versioned = || {
        TestRequest::get()
            .uri("/r")
            .insert_header(("x-version", "2"))
    };
    let moved = || {
        App::new()
            .route("/r", guarded())
            .route("/r", web::get().to(second))
    };

    assert_eq!(ask(moved(), Method::GET, "/r").await, answer(200, "second"));
    assert_eq!(send(moved(), versioned()).await, answer(200, "first"));
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::resource("/r").route(guarded()))
                })
                .route("/r", web::get().to(second))
        },
        || TestRequest::get().uri("/r"),
        answer(405, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn first_matching_route_inside_a_resource_answers() {
    assert_hidden(
        |earlier| {
            App::new().service(
                earlier
                    .add(web::resource("/r"), |resource| {
                        resource.route(web::get().to(first))
                    })
                    .route(web::get().to(second)),
            )
        },
        || TestRequest::get().uri("/r"),
        answer(200, "first"),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn scope_guard_that_fails_lets_the_next_scope_answer() {
    let app = |earlier: Earlier| {
        earlier
            .add(App::new(), |app| {
                app.service(
                    web::scope("/s")
                        .guard(guard::Header("x-version", "1"))
                        .route("/a", web::get().to(first)),
                )
            })
            .service(web::scope("/s").route("/b", web::get().to(second)))
    };

    assert_eq!(
        ask(app(Earlier::Registered), Method::GET, "/s/b").await,
        answer(200, "second")
    );
    assert_hidden(
        app,
        || {
            TestRequest::get()
                .uri("/s/b")
                .insert_header(("x-version", "1"))
        },
        answer(404, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn get_route_does_not_answer_or_hide_head() {
    let alone = || App::new().route("/r", web::get().to(first));
    let followed = || alone().route("/r", web::head().to(second));

    assert_eq!(ask(alone(), Method::GET, "/r").await, answer(200, "first"));
    assert_eq!(ask(alone(), Method::HEAD, "/r").await.status, 405);
    assert_eq!(ask(followed(), Method::HEAD, "/r").await.status, 200);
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
    let app = || App::new().service(one::a).service(two::b);

    assert_eq!(ask(app(), Method::GET, "/s/b").await, answer(200, "second"));
    assert_eq!(ask(app(), Method::GET, "/s/a").await, answer(200, "first"));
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

    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| app.configure(users))
                .configure(admins)
        },
        || TestRequest::get().uri("/same"),
        answer(200, "first"),
        "second",
    )
    .await;
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| app.configure(admins))
                .configure(users)
        },
        || TestRequest::get().uri("/same"),
        answer(200, "second"),
        "first",
    )
    .await;
}

#[actix_web::test]
async fn configure_inside_a_scope_adds_to_that_scope() {
    fn users(config: &mut web::ServiceConfig) {
        config.route("/a", web::get().to(first));
    }
    fn admins(config: &mut web::ServiceConfig) {
        config.route("/b", web::get().to(second));
    }
    let app = || App::new().service(web::scope("/s").configure(users).configure(admins));

    assert_eq!(ask(app(), Method::GET, "/s/b").await, answer(200, "second"));
    assert_eq!(ask(app(), Method::GET, "/s/a").await, answer(200, "first"));
}

#[actix_web::test]
async fn scope_default_service_does_not_return_to_later_services() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(
                        web::scope("/s")
                            .route("/a", web::get().to(first))
                            .default_service(web::to(fallback)),
                    )
                })
                .route("/s/b", web::get().to(second))
        },
        || TestRequest::get().uri("/s/b"),
        answer(200, "fallback"),
        "second",
    )
    .await;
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
    assert_eq!(ask(app(), Method::GET, "/s/a").await, answer(200, "first"));
}

#[actix_web::test]
async fn nested_scope_uses_the_app_default_instead_of_its_parent_default() {
    let app = || {
        App::new().default_service(web::to(app_fallback)).service(
            web::scope("/outer")
                .default_service(web::to(fallback))
                .service(web::scope("/inner").route("/a", web::get().to(first))),
        )
    };

    assert_eq!(
        ask(app(), Method::GET, "/outer/inner/missing").await,
        answer(200, "app fallback")
    );
    assert_eq!(
        ask(app(), Method::GET, "/outer/missing").await,
        answer(200, "fallback")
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
    let app = |earlier: Earlier| {
        App::new().service(
            earlier
                .add(web::scope("/api"), |scope| {
                    scope.service(web::resource("/v1/{name}").to(first))
                })
                .service(
                    web::scope("/v1")
                        .route("/users", web::get().to(second))
                        .route("/users/{id}", web::get().to(second)),
                ),
        )
    };

    assert_hidden(
        app,
        || TestRequest::get().uri("/api/v1/users"),
        answer(200, "first"),
        "second",
    )
    .await;
    assert_eq!(
        ask(app(Earlier::Registered), Method::GET, "/api/v1/users/7").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn scope_prefix_ends_at_a_segment_boundary() {
    let literal = || {
        App::new()
            .service(web::scope("/api").route("/x", web::get().to(first)))
            .route("/apiary", web::get().to(second))
    };

    assert_eq!(
        ask(literal(), Method::GET, "/apiary").await,
        answer(200, "second")
    );
    assert_eq!(
        ask(literal(), Method::GET, "/api/x").await,
        answer(200, "first")
    );
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| {
                    app.service(web::scope("/{tenant}").route("/x", web::get().to(first)))
                })
                .route("/apiary/y", web::get().to(second))
        },
        || TestRequest::get().uri("/apiary/y"),
        answer(404, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn slash_scope_matches_only_the_root_path() {
    let app = |earlier: Earlier| {
        earlier
            .add(App::new(), |app| {
                app.service(web::scope("/").route("/x", web::get().to(first)))
            })
            .route("/x", web::get().to(second))
            .route("/", web::get().to(second))
    };

    assert_eq!(
        ask(app(Earlier::Registered), Method::GET, "/x").await,
        answer(200, "second")
    );
    assert_eq!(
        ask(app(Earlier::Registered), Method::GET, "//x").await,
        answer(200, "first")
    );
    assert_hidden(
        app,
        || TestRequest::get().uri("/"),
        answer(404, ""),
        "second",
    )
    .await;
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
    let read = || web::resource("/r").route(web::get().to(first));
    let write = || web::resource("/r").route(web::post().to(second));
    let with_read = |mut list: Vec<Resource>| {
        list.push(read());
        list
    };

    assert_hidden(
        |earlier| App::new().service(services![earlier.add(Vec::new(), with_read), write()]),
        || TestRequest::post().uri("/r"),
        answer(405, ""),
        "second",
    )
    .await;
    assert_hidden(
        |earlier| {
            let mut list = earlier.add(Vec::new(), with_read);
            list.push(write());
            App::new().service(list)
        },
        || TestRequest::post().uri("/r"),
        answer(405, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn capture_name_does_not_matter() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| app.route("/u/{id}", web::get().to(first)))
                .route("/u/{name}", web::get().to(second))
        },
        || TestRequest::get().uri("/u/7"),
        answer(200, "first"),
        "second",
    )
    .await;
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
    assert_eq!(ask(app(), Method::GET, "/u/7").await, answer(200, "first"));
}

#[actix_web::test]
async fn both_tail_forms_hide_everything_below_them() {
    for pattern in ["/files/{tail:.*}", "/files/{tail}*"] {
        let app = |earlier: Earlier| {
            earlier
                .add(App::new(), |app| app.route(pattern, web::get().to(first)))
                .route("/files", web::get().to(second))
                .route("/files/", web::get().to(second))
                .route("/files/a/b", web::get().to(second))
        };

        for hidden in ["/files/a/b", "/files/"] {
            assert_hidden(
                app,
                || TestRequest::get().uri(hidden),
                answer(200, "first"),
                "second",
            )
            .await;
        }
        assert_eq!(
            ask(app(Earlier::Registered), Method::GET, "/files").await,
            answer(200, "second"),
            "{pattern}"
        );
    }
}

#[actix_web::test]
async fn resource_with_several_patterns_hides_each_of_them() {
    let app = |earlier: Earlier| {
        earlier
            .add(App::new(), |app| {
                app.service(web::resource(["/a", "/b/{id}"]).to(first))
            })
            .route("/a", web::get().to(second))
            .route("/b/me", web::get().to(second))
            .route("/c", web::get().to(second))
    };

    for hidden in ["/a", "/b/me"] {
        assert_hidden(
            app,
            || TestRequest::get().uri(hidden),
            answer(200, "first"),
            "second",
        )
        .await;
    }
    assert_eq!(
        ask(app(Earlier::Registered), Method::GET, "/c").await,
        answer(200, "second")
    );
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
    let app = || {
        App::new()
            .route("/u/{id}", web::get().to(first))
            .route("/u/a/b", web::get().to(second))
    };

    assert_eq!(
        ask(app(), Method::GET, "/u/a%2Fb").await,
        answer(200, "first")
    );
    assert_eq!(
        ask(app(), Method::GET, "/u/a/b").await,
        answer(200, "second")
    );
}

#[actix_web::test]
async fn redirect_hides_every_method_of_its_path() {
    assert_hidden(
        |earlier| {
            earlier
                .add(App::new(), |app| app.service(web::redirect("/old", "/new")))
                .route("/old", web::post().to(second))
        },
        || TestRequest::post().uri("/old"),
        answer(307, ""),
        "second",
    )
    .await;
}

#[actix_web::test]
async fn files_at_the_root_hide_every_later_route() {
    let directory = env!("CARGO_MANIFEST_DIR");
    let app = |earlier: Earlier| {
        earlier
            .add(App::new(), |app| app.service(Files::new("/", directory)))
            .route("/health", web::get().to(second))
            .route("/health", web::post().to(second))
    };
    let files_last = || {
        App::new()
            .route("/health", web::get().to(second))
            .service(Files::new("/", directory))
    };

    assert_hidden(
        app,
        || TestRequest::get().uri("/health"),
        answer(404, ""),
        "second",
    )
    .await;
    assert_hidden(
        app,
        || TestRequest::post().uri("/health"),
        answer(405, "Request did not meet this resource's requirements."),
        "second",
    )
    .await;
    assert_eq!(
        ask(files_last(), Method::GET, "/health").await,
        answer(200, "second")
    );
    assert_eq!(
        ask(files_last(), Method::GET, "/Cargo.toml").await.status,
        200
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
