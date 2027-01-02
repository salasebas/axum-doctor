mod paths;

use actix_files::Files;
use actix_web::web::{get, post, resource, scope};
use actix_web::{guard, services, web, App, HttpResponse, HttpServer, Route};

async fn list() -> HttpResponse {
    HttpResponse::Ok().finish()
}

async fn create() -> HttpResponse {
    HttpResponse::Ok().finish()
}

async fn show() -> HttpResponse {
    HttpResponse::Ok().finish()
}

async fn not_found() -> HttpResponse {
    HttpResponse::NotFound().finish()
}

struct Status;

impl Status {
    async fn live() -> HttpResponse {
        HttpResponse::Ok().finish()
    }
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    HttpServer::new(|| {
        App::new()
            .route("/users", web::get().to(list))
            .route("/users", web::post().to(create))
            .service(
                web::resource("/users/{id}")
                    .name("user")
                    .get(show)
                    .route(web::method(actix_web::http::Method::DELETE).to(show))
                    .default_service(web::to(not_found)),
            )
            .service(web::resource(["/a", "/b"]).to(list))
            .service(
                web::scope("/admin")
                    .guard(guard::Header("x-admin", "1"))
                    .service(web::scope("/v1").route("", web::get().to(list)))
                    .route("jobs", web::get().guard(guard::fn_guard(|_| true)).to(list))
                    .default_service(web::route().to(not_found)),
            )
            .service(web::redirect("/old", "/users"))
            .service(web::service("/raw").guard(guard::Get()).finish(raw))
            .service(Files::new("/static", "./static").show_files_listing())
            .service((
                resource("/tuple").route(get().to(list)),
                scope("/inner").route("/x", post().to(create)),
            ))
            .service(vec![resource("/first").get(list), resource("/second").get(list)])
            .service(services![
                web::resource("/third").get(list),
                web::resource("/fourth")
                    .guard(guard::Any(guard::Get()).or(guard::Post()))
                    .to(list),
            ])
            .route("/live", web::get().to(Status::live))
            .route("/closure", web::get().to(|| async { list().await }))
            .route("/silent", Route::new())
            .service(paths::routes())
            .default_service(web::to(not_found))
    })
    .bind(("127.0.0.1", 8080))?
    .run()
    .await
}

fn metrics() {
    HttpServer::new(|| App::default().route("/metrics", web::get().to(list)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[actix_web::test]
    async fn lists_users() {
        actix_web::test::init_service(App::new().route("/only-in-tests", web::get().to(list))).await;
    }
}
