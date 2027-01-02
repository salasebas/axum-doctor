use super::*;

#[test]
fn a_return_inside_a_branch_keeps_the_branch_conditional() -> TestResult {
    assert_routes(
        &registering(
            "if s.admin {
                cfg.route(\"/x\", web::get().to(ok));
                if s.read_only { return; }
                cfg.route(\"/y\", web::get().to(ok));
            }
            cfg.route(\"/x\", web::post().to(ok));",
        ),
        ["? GET /x ok", "? GET /y ok", "? POST /x ok"],
    )
}

#[test]
fn branches_that_meet_twice_list_an_entry_once() -> TestResult {
    assert_routes(
        &registering(
            "'done: {
                if s.admin {
                    cfg.route(\"/a\", web::get().to(ok));
                } else {
                    cfg.route(\"/b\", web::get().to(ok));
                    if s.read_only { break 'done; }
                }
                cfg.route(\"/c\", web::get().to(ok));
            }
            cfg.route(\"/a\", web::get().to(ok));",
        ),
        ["? GET /a ok", "? GET /b ok", "? GET /c ok", "GET /a ok"],
    )
}

#[test]
fn versions_of_an_app_from_several_returns_are_joined() -> TestResult {
    assert_routes(
        "fn build(a: bool, b: bool) -> Result<App<()>, ()> {
            let app = App::new().route(\"/all\", web::get().to(ok));
            if a { return Ok(app.route(\"/a\", web::get().to(ok))); }
            if b { return Ok(App::new().route(\"/other\", web::get().to(ok))); }
            Ok(app.route(\"/b\", web::get().to(ok)))
        }
        fn main() { HttpServer::new(|| build(true, false).unwrap().route(\"/a\", web::post().to(ok))); }",
        [
            "GET /all ok",
            "? GET /a ok",
            "? GET /b ok",
            "POST /a ok",
            "GET /other ok",
            "POST /a ok",
        ],
    )
}

#[test]
fn versions_of_an_app_that_branches_pass_on_are_joined() -> TestResult {
    assert_routes(
        "fn main() {
            let app = App::new().route(\"/all\", web::get().to(ok));
            if std::env::args().len() > 1 {
                actix_web::test::init_service(app.route(\"/a\", web::get().to(ok)));
            } else {
                actix_web::test::init_service(app.route(\"/b\", web::get().to(ok)));
            }
        }",
        ["GET /all ok", "? GET /a ok", "? GET /b ok"],
    )
}

#[test]
fn code_after_a_question_mark_may_not_run() -> TestResult {
    assert_routes(
        "fn register(cfg: &mut web::ServiceConfig) -> Result<(), ()> {
            cfg.route(\"/first\", web::get().to(ok));
            check()?;
            cfg.route(\"/x\", web::get().to(ok));
            Ok(())
        }
        fn main() { HttpServer::new(|| App::new().configure(|cfg| {
            let _ = register(cfg);
            cfg.route(\"/x\", web::post().to(ok));
        })); }",
        ["GET /first ok", "? GET /x ok", "POST /x ok"],
    )
}

#[test]
fn macros_that_return_end_the_function() -> TestResult {
    for leave in [
        "anyhow::ensure!(admin, \"not an admin\");",
        "if !admin { anyhow::bail!(\"not an admin\"); }",
    ] {
        assert_routes(
            &format!(
                "fn register(cfg: &mut web::ServiceConfig, admin: bool) -> anyhow::Result<()> {{
                    cfg.route(\"/first\", web::get().to(ok));
                    {leave}
                    cfg.route(\"/x\", web::get().to(ok));
                    Ok(())
                }}
                fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{
                    let _ = register(cfg, true);
                    cfg.route(\"/x\", web::post().to(ok));
                }})); }}"
            ),
            ["GET /first ok", "? GET /x ok", "POST /x ok"],
        )?;
    }
    Ok(())
}

#[test]
fn code_after_bail_never_runs() -> TestResult {
    assert_routes(
        &registering(
            "if s.admin { bail!(\"no\"); cfg.route(\"/never\", web::get().to(ok)); }
            cfg.route(\"/x\", web::get().to(ok));",
        ),
        ["? GET /x ok"],
    )
}

#[test]
fn a_scope_of_a_function_that_can_fail_is_certain_once_unwrapped() -> TestResult {
    assert_routes(
        "fn api(valid: bool) -> Result<Scope, ()> {
            check()?;
            if !valid { return Err(()); }
            Ok(web::scope(\"/api\").route(\"/x\", web::get().to(ok)))
        }
        fn main() { HttpServer::new(|| {
            let app = App::new().service(api(true).unwrap());
            match api(false) {
                Ok(scope) => app.service(scope),
                Err(_) => app,
            }
        }); }",
        ["GET /api/x ok", "? GET /api/x ok"],
    )
}

#[test]
fn the_fallback_of_a_missing_scope_is_an_alternative() -> TestResult {
    assert_routes(
        "fn api() -> Option<Scope> { Some(web::scope(\"/api\").route(\"/x\", web::get().to(ok))) }
        fn main() { HttpServer::new(|| App::new()
            .service(api().unwrap_or_else(|| web::scope(\"/none\").route(\"/x\", web::get().to(ok))))
            .route(\"/api/x\", web::get().to(ok))); }",
        ["? GET /api/x ok", "? GET /none/x ok", "GET /api/x ok"],
    )
}

#[test]
fn a_labeled_break_skips_the_rest_of_its_block() -> TestResult {
    assert_routes(
        &registering(
            "'setup: {
                cfg.route(\"/first\", web::get().to(ok));
                if s.read_only { break 'setup; }
                cfg.route(\"/x\", web::get().to(ok));
            }
            cfg.route(\"/x\", web::post().to(ok));",
        ),
        ["GET /first ok", "? GET /x ok", "POST /x ok"],
    )
}

#[test]
fn a_labeled_break_leaves_every_loop_inside() -> TestResult {
    assert_routes(
        &registering(
            "'setup: {
                for name in &s.names {
                    if name.is_empty() { break 'setup; }
                }
                cfg.route(\"/x\", web::get().to(ok));
            }
            cfg.route(\"/x\", web::post().to(ok));",
        ),
        ["? GET /x ok", "POST /x ok"],
    )
}

#[test]
fn a_loop_passes_on_the_value_of_its_breaks() -> TestResult {
    assert_routes(
        "fn main() {
            HttpServer::new(|| {
                let app = loop { break App::new().route(\"/x\", web::get().to(ok)); };
                app.route(\"/x\", web::post().to(ok))
            });
        }",
        ["GET /x ok", "POST /x ok"],
    )
}

#[test]
fn the_right_side_of_a_lazy_operator_may_not_run() -> TestResult {
    assert_routes(
        "struct Settings { admin: bool, enabled: bool }
        fn admin(cfg: &mut web::ServiceConfig) -> bool { cfg.route(\"/x\", web::get().to(ok)); true }
        fn register(cfg: &mut web::ServiceConfig, s: &Settings) {
            let _ = s.admin && admin(cfg);
            cfg.route(\"/x\", web::post().to(ok));
            s.enabled || return;
            cfg.route(\"/y\", web::get().to(ok));
        }
        fn serve(s: &'static Settings) { HttpServer::new(move || App::new().configure(|cfg| {
            register(cfg, s);
            cfg.route(\"/y\", web::post().to(ok));
        })); }",
        ["? GET /x ok", "POST /x ok", "? GET /y ok", "POST /y ok"],
    )
}

#[test]
fn each_argument_behind_cfg_is_conditional() -> TestResult {
    with_routes(
        "fn main() { HttpServer::new(|| App::new()
            .app_data(#[cfg(unix)] big(), #[cfg(not(unix))] small())
            .app_data(#[cfg(unix)] only())
            .route(#[cfg(unix)] \"/a\", #[cfg(not(unix))] \"/b\", web::get().to(ok))
            .service(#[cfg(unix)] web::resource(\"/c\").get(ok), #[cfg(not(unix))] web::resource(\"/d\").get(ok))
            .service(vec![#[cfg(unix)] web::resource(\"/e\").get(ok), web::resource(\"/f\").get(ok)])
            .configure(#[cfg(unix)] |cfg| { cfg.route(\"/g\", web::get().to(ok)); })
            .service(web::resource(\"/h\").route(#[cfg(unix)] web::get().to(ok), #[cfg(not(unix))] web::post().to(ok)))
            .default_service(#[cfg(unix)] web::to(ok))); }",
        |index, _| {
            let app = &index.apps[0];
            let conditional = |text: &str| (text.to_owned(), Presence::Conditional);
            assert_eq!(
                texts(&app.setup.app_data),
                ["#[cfg(unix)] big()", "#[cfg(not(unix))] small()", "#[cfg(unix)] only()"].map(conditional)
            );
            assert_eq!(
                certainty(app),
                [
                    "GET <unknown> ok",
                    "? GET /c ok",
                    "? GET /d ok",
                    "? GET /e ok",
                    "GET /f ok",
                    "? GET /g ok",
                    "? GET /h ok",
                    "? POST /h ok",
                    "? FALLBACK - ok",
                ]
            );
        },
    )
}

#[test]
fn every_default_service_that_a_branch_can_set_is_kept() -> TestResult {
    assert_routes(
        "async fn a() -> HttpResponse { ok().await }
        async fn b() -> HttpResponse { ok().await }
        async fn c() -> HttpResponse { ok().await }
        fn main() { HttpServer::new(|| {
            let mut app = App::new().default_service(web::to(a));
            if admin() { app = app.default_service(web::to(b)); }
            let mut scope = web::scope(\"/s\").default_service(web::to(a)).default_service(web::to(b));
            let resource = web::resource(\"/r\");
            let resource = if admin() { resource.default_service(web::to(c)) } else { resource };
            app.service(scope).service(resource)
        }); }",
        [
            "FALLBACK /s b",
            "? FALLBACK /r c",
            "? FALLBACK - b",
            "? FALLBACK - a",
        ],
    )
}
