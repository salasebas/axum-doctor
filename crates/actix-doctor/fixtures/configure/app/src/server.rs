use actix_web::dev::HttpServiceFactory;
use actix_web::{web, HttpResponse, Resource, Scope};

pub struct Api;

impl Api {
    pub async fn create() -> HttpResponse {
        HttpResponse::Ok().finish()
    }

    pub fn routes(prefix: &str) -> Scope {
        web::scope(prefix).service(Self::inner())
    }

    fn inner() -> Resource {
        web::resource("/inner").post(Self::create)
    }
}

pub fn item() -> Resource {
    web::resource("/item").put(Api::create)
}

pub fn anything() -> impl HttpServiceFactory {
    web::scope("/anything").route("", web::get().to(shared_routes::reexported))
}

pub fn not_mounted(cfg: &mut web::ServiceConfig) {
    cfg.service(not_mounted_scope());
}

fn not_mounted_scope() -> Scope {
    web::scope("/spare").route("/x", web::get().to(Api::create))
}
