use actix_web::HttpResponse;

pub async fn shared() -> HttpResponse {
    HttpResponse::Ok().finish()
}
