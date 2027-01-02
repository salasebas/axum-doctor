mod server;
mod users;

use actix_web::{web, App, HttpServer};

mod inline {
    use actix_web::web;

    pub fn config(cfg: &mut web::ServiceConfig) {
        cfg.service(web::resource("/inline").get(crate::users::list));
    }
}

fn health<State: 'static>(cfg: &mut web::ServiceConfig) {
    cfg.route("/health", web::get().to(users::list));
}

fn with_prefix(prefix: &'static str) -> impl Fn(&mut web::ServiceConfig) {
    move |cfg| {
        cfg.route(prefix, web::get().to(users::list));
    }
}

fn nested(cfg: &mut web::ServiceConfig) {
    cfg.configure(inline::config)
        .service(web::scope("/deep").configure(users::config));
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let register = |cfg: &mut web::ServiceConfig| {
        cfg.route("/variable", web::get().to(users::list));
    };
    HttpServer::new(move || {
        App::new()
            .configure(users::config)
            .configure(health::<String>)
            .configure(|cfg| {
                cfg.route("/closure", web::get().to(users::list));
            })
            .configure(register)
            .configure(with_prefix("/returned"))
            .configure(nested)
            .configure(shared_routes::api::config)
            .service(web::scope("/one").configure(users::config))
            .service(server::Api::routes("/two"))
            .service(server::item())
            .service(server::anything())
    })
    .run()
    .await
}
