use actix_web::{get, post as create, route, routes, scope, web, App, HttpResponse, HttpServer};

#[get("/users/{id}", name = "user")]
async fn user() -> HttpResponse {
    HttpResponse::Ok().finish()
}

#[actix_web::delete("/users/{id}")]
async fn remove() -> HttpResponse {
    HttpResponse::Ok().finish()
}

#[create("/users", guard = "is_json", app_data = web::JsonConfig::default().limit(8), wrap = "limits()")]
async fn add() -> HttpResponse {
    HttpResponse::Ok().finish()
}

#[route("/files", method = "GET", method = "HEAD")]
async fn files() -> HttpResponse {
    HttpResponse::Ok().finish()
}

#[routes]
#[get("/status")]
#[head("/status")]
#[get("/health")]
async fn status() -> HttpResponse {
    HttpResponse::Ok().finish()
}

#[scope("/shop")]
mod shop {
    use super::*;

    #[get("/cart")]
    pub async fn cart() -> HttpResponse {
        HttpResponse::Ok().finish()
    }

    #[actix_web::get("/unprefixed")]
    pub async fn unprefixed() -> HttpResponse {
        HttpResponse::Ok().finish()
    }

    pub mod nested {
        use actix_web::{get, HttpResponse};

        #[get("/nested")]
        pub async fn nested() -> HttpResponse {
            HttpResponse::Ok().finish()
        }
    }
}

mod same_name {
    use actix_web::{delete, HttpResponse};

    #[delete("/same-name")]
    pub async fn delete() -> HttpResponse {
        HttpResponse::Ok().finish()
    }

    pub fn routes() -> actix_web::Scope {
        actix_web::web::scope("/scoped").service(delete)
    }
}

#[get("/never-registered")]
async fn unused() -> HttpResponse {
    HttpResponse::Ok().finish()
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    HttpServer::new(|| {
        App::new()
            .service(user)
            .service(remove)
            .service(add)
            .service(web::scope("/api").service(files).service(status))
            .service(shop::cart)
            .service(shop::unprefixed)
            .service(shop::nested::nested)
            .service(same_name::routes())
    })
    .run()
    .await
}
