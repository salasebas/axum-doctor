use super::*;

#[test]
fn an_async_block_returns_only_from_itself() -> TestResult {
    assert_routes(
        "async fn main() {
            tokio::spawn(async { wait().await; std::process::exit(0) });
            tokio::spawn(async { if stop() { return; } wait().await; });
            HttpServer::new(|| App::new().route(\"/x\", web::get().to(ok)));
        }",
        ["GET /x ok"],
    )
}

#[test]
fn a_condition_registers_before_either_branch() -> TestResult {
    assert_routes(
        "fn register(cfg: &mut web::ServiceConfig) -> Result<(), ()> {
            cfg.route(\"/x\", web::get().to(ok));
            Ok(())
        }
        fn main() { HttpServer::new(|| App::new().configure(|cfg| {
            if let Err(error) = register(cfg) { panic!(\"{error:?}\") }
            cfg.route(\"/x\", web::post().to(ok));
        })); }",
        ["GET /x ok", "POST /x ok"],
    )
}

#[test]
fn a_guard_registers_even_when_its_arm_does_not_run() -> TestResult {
    assert_routes(
        &registering(
            "fn add(cfg: &mut web::ServiceConfig) -> bool { cfg.route(\"/x\", web::get().to(ok)); false }
            match s.admin {
                true if add(cfg) => panic!(),
                _ => {}
            }
            cfg.route(\"/x\", web::post().to(ok));",
        ),
        ["? GET /x ok", "POST /x ok"],
    )
}

#[test]
fn calls_inside_other_expressions_run() -> TestResult {
    assert_routes(
        "struct Limits { low: bool, high: bool }
        fn add(cfg: &mut web::ServiceConfig, path: &'static str) -> usize { cfg.route(path, web::get().to(ok)); 0 }
        fn main() { HttpServer::new(|| App::new().configure(|cfg| {
            let _ = !add(cfg, \"/not\");
            let _ = [0][add(cfg, \"/index\")];
            let _ = add(cfg, \"/from\")..add(cfg, \"/to\");
            let _ = Limits { low: true, ..limits(add(cfg, \"/rest\")) };
            let _ = [add(cfg, \"/repeated\"); 2];
            cfg.route(\"/not\", web::post().to(ok));
        })); }",
        [
            "GET /not ok",
            "GET /index ok",
            "GET /from ok",
            "GET /to ok",
            "GET /rest ok",
            "GET /repeated ok",
            "POST /not ok",
        ],
    )
}

#[test]
fn an_app_inside_a_macro_is_listed() -> TestResult {
    with_routes(
        "async fn first() { tokio::select! {
            _ = HttpServer::new(|| App::new().route(\"/x\", web::get().to(ok))).run() => {}
            _ = stop() => {}
        } }
        async fn second() { tokio::try_join!(actix_web::HttpServer::new(app).run()); }
        fn third() { println!(\"App::new()\"); }",
        |index, _| {
            let found: Vec<_> = index.apps.iter().map(|app| causes(&app.services)).collect();
            assert_eq!(found, [[Cause::Macro], [Cause::Macro]]);
        },
    )
}

#[test]
fn services_keep_the_place_of_an_unread_one() -> TestResult {
    assert_routes(
        "fn main() { HttpServer::new(|| App::new()
            .route(\"/a\", web::get().to(ok))
            .service(outside())
            .service(web::scope(\"/s\")
                .service(web::resource(\"/r\").route(web::get().to(ok)).route(outside()).route(web::post().to(ok)))
                .default_service(web::to(ok)))
            .route(\"/b\", web::get().to(ok))); }",
        [
            "GET /a ok",
            "UNRESOLVED CustomService outside()",
            "GET /s/r ok",
            "UNRESOLVED CustomService outside()",
            "POST /s/r ok",
            "FALLBACK /s ok",
            "GET /b ok",
        ],
    )
}

#[test]
fn apps_that_differ_only_in_order_are_both_listed() -> TestResult {
    assert_routes(
        "fn serve(first: fn(&mut web::ServiceConfig), second: fn(&mut web::ServiceConfig)) {
            HttpServer::new(move || App::new().configure(first).configure(second));
        }
        fn known(cfg: &mut web::ServiceConfig) { cfg.route(\"/x\", web::get().to(ok)); }
        fn unknown(cfg: &mut web::ServiceConfig) { cfg.service(outside()); }
        fn one() { serve(known, unknown); }
        fn two() { serve(unknown, known); }
        fn three() { serve(known, unknown); }",
        [
            "GET /x ok",
            "UNRESOLVED CustomService outside()",
            "UNRESOLVED CustomService outside()",
            "GET /x ok",
        ],
    )
}

#[test]
fn a_scan_of_many_costly_functions_ends() -> TestResult {
    let roots = (0..4)
        .map(|root| {
            let levels = (0..16)
                .map(|level| {
                    let next = level + 1;
                    format!("fn r{root}_{level}(cfg: &mut web::ServiceConfig) {{ r{root}_{next}(cfg); r{root}_{next}(cfg); }}\n")
                })
                .collect::<String>();
            format!(
                "{levels}fn r{root}_16(cfg: &mut web::ServiceConfig) {{ cfg.route(\"/x\", web::get().to(ok)); }}
                fn main{root}() {{ HttpServer::new(|| App::new().configure(r{root}_0)); }}\n"
            )
        })
        .collect::<String>();
    with_routes(&roots, |index, _| {
        assert_eq!(index.apps.len(), 4);
        for app in &index.apps {
            assert!(causes(&app.services).contains(&Cause::TooLarge));
        }
        assert!(index.count_routes() < 30_000);
    })
}
