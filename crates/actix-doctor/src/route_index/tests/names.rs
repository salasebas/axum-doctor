use super::*;

const UNIX_AND_WINDOWS: &str = "
    mod unix {
        use super::*;
        pub const PATH: &str = \"/unix\";
        pub fn routes(cfg: &mut web::ServiceConfig) { cfg.route(\"/x\", web::get().to(ok)); }
    }
    mod windows {
        use super::*;
        pub const PATH: &str = \"/windows\";
        pub fn routes(cfg: &mut web::ServiceConfig) { cfg.route(\"/y\", web::get().to(ok)); }
    }\n";

#[test]
fn imports_of_one_name_behind_cfg_conflict() -> TestResult {
    let both = "#[cfg(unix)] use unix::{routes, PATH};
        #[cfg(windows)] use windows::{routes, PATH};";
    let register = "HttpServer::new(|| App::new()
        .configure(routes)
        .route(PATH, web::get().to(ok))
        .route(\"/x\", web::post().to(ok)));";
    for (in_module, in_block) in [(both, ""), ("", both)] {
        let source =
            format!("{UNIX_AND_WINDOWS}{in_module}\nfn main() {{ {in_block} {register} }}");
        with_routes(&source, |index, _| {
            assert_eq!(
                certainty(&index.apps[0]),
                [
                    "UNRESOLVED SeveralFunctions routes",
                    "GET <unknown> ok",
                    "POST /x ok",
                ]
            );
        })?;
    }
    Ok(())
}

#[test]
fn items_of_one_name_behind_cfg_are_alternatives() -> TestResult {
    assert_routes(
        "fn main() {
            #[cfg(unix)] const PATH: &str = \"/unix\";
            #[cfg(not(unix))] const PATH: &str = \"/other\";
            #[cfg(unix)] fn add(cfg: &mut web::ServiceConfig) { cfg.route(\"/x\", web::get().to(ok)); }
            #[cfg(not(unix))] fn add(cfg: &mut web::ServiceConfig) { cfg.route(\"/y\", web::get().to(ok)); }
            HttpServer::new(|| App::new()
                .configure(add)
                .route(PATH, web::get().to(ok))
                .route(\"/x\", web::post().to(ok)));
        }",
        [
            "? GET /x ok",
            "? GET /y ok",
            "GET <unknown> ok",
            "POST /x ok",
        ],
    )
}

#[test]
fn an_import_behind_cfg_does_not_hide_a_glob() -> TestResult {
    assert_routes(
        &format!(
            "{UNIX_AND_WINDOWS}
            #[cfg(unix)] use unix::routes;
            use windows::*;
            fn main() {{ HttpServer::new(|| App::new().configure(routes).route(\"/x\", web::get().to(ok))); }}"
        ),
        [
            "UNRESOLVED SeveralFunctions routes",
            "GET /x ok",
            "GET /x ok",
            "GET /y ok",
        ],
    )
}

#[test]
fn a_declared_item_hides_a_glob_import() -> TestResult {
    assert_routes(
        "mod routes {
            use actix_web::{web::*, *};
            use super::ok;
            fn scope(_: &str) -> Scope { web::scope(\"/mine\").route(\"/x\", get().to(ok)) }
            struct App;
            impl App { fn new() -> Self { Self } }
            pub fn all(cfg: &mut ServiceConfig) {
                App::new();
                cfg.service(scope(\"/theirs\")).route(\"/theirs/x\", get().to(ok));
            }
        }
        fn main() { HttpServer::new(|| App::new().configure(routes::all)); }",
        ["GET /mine/x ok", "GET /theirs/x ok"],
    )
}

#[test]
fn a_block_declares_items_for_itself_only() -> TestResult {
    assert_routes(
        "mod a { use super::*; pub fn add(cfg: &mut web::ServiceConfig) { cfg.route(\"/a\", web::get().to(ok)); } }
        mod b { use super::*; pub fn add(cfg: &mut web::ServiceConfig) { cfg.route(\"/b\", web::get().to(ok)); } }
        fn main() { HttpServer::new(|| App::new().configure(|cfg| {
            use a::*;
            { use b::add; add(cfg); }
            add(cfg);
        })); }",
        ["GET /b ok", "GET /a ok"],
    )
}

#[test]
fn a_method_runs_only_for_the_type_of_its_receiver() -> TestResult {
    assert_routes(
        "struct Users { orders: Orders }
        struct Orders;
        impl Users { fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/users\", web::get().to(ok)); } }
        impl Orders {
            fn new() -> Self { Self }
            fn list(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/orders\", web::get().to(ok)); }
        }
        fn register(cfg: &mut web::ServiceConfig, users: &Users) {
            users.add(cfg);
            users.orders.list(cfg);
            let orders = Orders::new();
            orders.list(cfg);
            outside().add(cfg);
            orders.add(cfg);
            cfg.route(\"/users\", web::post().to(ok));
        }
        fn serve(users: &'static Users) { HttpServer::new(move || App::new().configure(|cfg| register(cfg, users))); }",
        [
            "GET /users ok",
            "GET /orders ok",
            "GET /orders ok",
            "UNRESOLVED UnknownMethod outside().add(cfg)",
            "UNRESOLVED UnknownMethod orders.add(cfg)",
            "POST /users ok",
        ],
    )
}

#[test]
fn only_a_known_method_is_a_method_guard() -> TestResult {
    assert_routes(
        "struct Allowed;
        impl Allowed { const GET: actix_web::http::Method = actix_web::http::Method::POST; }
        fn main() { HttpServer::new(|| App::new()
            .route(\"/x\", web::method(actix_web::http::Method::GET).to(ok))
            .route(\"/x\", web::method(Allowed::GET).to(ok))
            .route(\"/x\", web::method(settings::METHOD).to(ok))
            .route(\"/x\", web::get().to(ok))); }",
        ["GET /x ok", "ANY /x ok", "ANY /x ok", "GET /x ok"],
    )
}

#[test]
fn a_short_path_next_to_an_import_in_a_block_resolves() -> TestResult {
    with_routes(
        &format!(
            "{UNIX_AND_WINDOWS}
            mod both {{
                #[cfg(unix)] pub use super::unix::routes;
                #[cfg(windows)] pub use super::windows::routes;
            }}
            use both::routes;
            fn main() {{
                use std::io::Write;
                HttpServer::new(|| App::new().configure(routes).route(\"/x\", web::get().to(ok)));
            }}"
        ),
        |index, _| {
            assert_eq!(
                certainty(&index.apps[0]),
                ["UNRESOLVED SeveralFunctions routes", "GET /x ok"]
            );
        },
    )
}

#[test]
fn scope_attributes_only_change_the_methods_that_actix_recognizes() -> TestResult {
    assert_routes(
        "#[cfg(unix)]
        #[actix_web::scope(\"/v1\")]
        mod api {
            use actix_web::{get, post as create, HttpResponse};
            #[get(\"/a\")] pub async fn read() -> HttpResponse { HttpResponse::Ok().finish() }
            #[create(\"/b\")] pub async fn write() -> HttpResponse { HttpResponse::Ok().finish() }
        }
        #[cfg(not(unix))]
        #[actix_web::scope(\"/v2\")]
        mod api {
            use actix_web::{get, HttpResponse};
            #[get(\"/a\")] pub async fn read() -> HttpResponse { HttpResponse::Ok().finish() }
        }
        fn main() { HttpServer::new(|| App::new().service(api::read).service(api::write)); }",
        [
            "? GET /v1/a api::read",
            "? GET /v2/a api::read",
            "POST /b api::write",
        ],
    )
}

#[test]
fn a_name_search_that_is_cut_short_hides_no_app() -> TestResult {
    let modules = 40;
    let globs = (0..modules)
        .map(|module| format!("pub use super::m{module}::*;"))
        .collect::<String>();
    let modules = (0..modules)
        .map(|module| format!("pub mod m{module} {{ {globs} }}\n"))
        .collect::<String>();
    with_routes(
        &format!(
            "{modules}
            mod server {{
                use super::m0::*;
                pub fn serve() {{ HttpServer::new(|| App::new().configure(routes)); }}
            }}
            mod far {{
                use super::m0::missing::*;
                pub fn serve() {{ HttpServer::new(|| App::new().configure(routes)); }}
            }}
            fn main() {{ server::serve(); far::serve(); HttpServer::new(|| App::new().configure(m1::routes).route(\"/x\", web::get().to(ok))); }}"
        ),
        |index, _| {
            assert_eq!(index.apps.len(), 3, "{:?}", index.apps);
            for app in &index.apps {
                assert!(causes(&app.services).contains(&Cause::TooLarge));
            }
        },
    )
}
