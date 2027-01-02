use actix_web::{web, HttpResponse};

pub async fn list() -> HttpResponse {
    HttpResponse::Ok().finish()
}

pub fn config(cfg: &mut web::ServiceConfig) {
    cfg.service(web::resource("/users").get(list).post(super::server::Api::create))
        .default_service(web::to(list));
}
