use actix_web::{web, App, HttpResponse, HttpServer};

async fn old() -> HttpResponse {
    HttpResponse::Ok().finish()
}

fn main() {
    HttpServer::new(|| App::new().route("/version-3", web::get().to(old)));
}
