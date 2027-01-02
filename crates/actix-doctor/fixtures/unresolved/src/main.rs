use actix_web::dev::{AppService, HttpServiceFactory};
use actix_web::{web, App, HttpResponse, HttpServer};
use actix_web_static_files::ResourceFiles;

async fn ok() -> HttpResponse {
    HttpResponse::Ok().finish()
}

macro_rules! generated {
    ($name:ident) => {
        #[actix_web::get("/generated")]
        async fn $name() -> HttpResponse {
            HttpResponse::Ok().finish()
        }
    };
}

generated!(from_macro);

trait Module {
    fn configure(&self, cfg: &mut web::ServiceConfig);
}

struct Users;
struct Orders;

impl Module for Users {
    fn configure(&self, cfg: &mut web::ServiceConfig) {
        cfg.route("/users", web::get().to(ok));
    }
}

impl Module for Orders {
    fn configure(&self, cfg: &mut web::ServiceConfig) {
        cfg.route("/orders", web::get().to(ok));
    }
}

struct Custom;

impl HttpServiceFactory for Custom {
    fn register(self, _: &mut AppService) {}
}

fn recursive(cfg: &mut web::ServiceConfig) {
    cfg.route("/recursive", web::get().to(ok));
    recursive(cfg);
}

mod north {
    pub fn routes() -> actix_web::Scope {
        actix_web::web::scope("/north")
    }
}

mod south {
    pub fn routes() -> actix_web::Scope {
        actix_web::web::scope("/south")
    }
}

mod both {
    #[cfg(unix)]
    pub use super::north::*;
    #[cfg(not(unix))]
    pub use super::south::*;
}

pub fn serve<F: HttpServiceFactory + 'static>(extra: fn() -> F, modules: &'static [&'static dyn Module]) {
    HttpServer::new(move || {
        App::new()
            .route("/first", web::get().to(ok))
            .service(extra())
            .service(ResourceFiles::new("/assets", assets()))
            .configure(|cfg| {
                for module in modules {
                    module.configure(cfg);
                }
            })
            .service(from_macro)
            .service(Custom)
            .service(web::scope("/nested").configure(recursive))
            .service(both::routes())
            .service(table()[0])
            .service(web::resource("/resource").route(table()[1]))
            .route("/last", web::get().to(ok))
    });
}

fn main() {}
