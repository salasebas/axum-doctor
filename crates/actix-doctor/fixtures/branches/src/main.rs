use actix_web::{web, App, HttpResponse, HttpServer, Scope};

async fn ok() -> HttpResponse {
    HttpResponse::Ok().finish()
}

struct Settings {
    admin: bool,
    mode: u8,
    names: Vec<String>,
}

fn admin(enabled: bool) -> Scope {
    let mut scope = web::scope("/admin").route("/always", web::get().to(ok));
    if enabled {
        scope = scope.route("/branch", web::get().to(ok));
    } else {
        scope = scope.route("/branch", web::post().to(ok));
    }
    scope.route("/after", web::get().to(ok))
}

fn early(cfg: &mut web::ServiceConfig, settings: &Settings) {
    cfg.route("/before-return", web::get().to(ok));
    if settings.mode == 0 {
        return;
    }
    cfg.route("/after-return", web::get().to(ok));
}

fn stops(cfg: &mut web::ServiceConfig, settings: &Settings) {
    if settings.mode == 9 {
        panic!("unsupported mode");
    }
    cfg.route("/after-panic", web::get().to(ok));
}

fn repeated(cfg: &mut web::ServiceConfig, settings: &Settings) {
    for name in &settings.names {
        if name.is_empty() {
            continue;
        }
        cfg.route("/in-loop", web::get().to(ok));
        cfg.route(name, web::get().to(ok));
    }
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let settings = Settings { admin: true, mode: 1, names: Vec::new() };
    HttpServer::new(move || {
        let app = App::new();
        #[cfg(feature = "extra")]
        let app = app.route("/feature", web::get().to(ok));
        let app = match settings.mode {
            1 => app.route("/one", web::get().to(ok)),
            2 => app.route("/two", web::get().to(ok)),
            _ => app,
        };
        let chosen = if settings.admin {
            web::scope("/left").route("/x", web::get().to(ok))
        } else {
            web::scope("/right").route("/x", web::get().to(ok))
        };
        app.service(chosen)
            .service(admin(settings.admin))
            .service(
                web::scope("/argument").service(
                    #[cfg(feature = "extra")]
                    web::resource("/on").get(ok),
                    #[cfg(not(feature = "extra"))]
                    web::resource("/off").get(ok),
                ),
            )
            .configure(|cfg| early(cfg, &settings))
            .configure(|cfg| stops(cfg, &settings))
            .configure(|cfg| repeated(cfg, &settings))
            .route("/last", web::get().to(ok))
    })
    .run()
    .await
}
