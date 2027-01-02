use actix_web::{get, App, HttpResponse, HttpServer};
use utoipa_actix_web::{scope, service_config::ServiceConfig, AppExt};
use utoipa_swagger_ui::SwaggerUi;

#[get("/users")]
async fn users() -> HttpResponse {
    HttpResponse::Ok().finish()
}

#[get("/orders")]
async fn orders() -> HttpResponse {
    HttpResponse::Ok().finish()
}

fn api(cfg: &mut ServiceConfig) {
    cfg.service(orders);
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    HttpServer::new(|| {
        let (app, document) = App::new()
            .into_utoipa_app()
            .map(|app| app.wrap(actix_web::middleware::Logger::default()))
            .service(scope::scope("/v1").service(users))
            .service(scope("/v2").configure(api))
            .openapi_service(|api| SwaggerUi::new("/docs/{_:.*}").url("/openapi.json", api))
            .split_for_parts();
        app.service(SwaggerUi::new("/more/{_:.*}").url("/more.json", document))
    })
    .run()
    .await
}
