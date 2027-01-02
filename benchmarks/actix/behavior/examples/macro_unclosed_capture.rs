#[actix_web::get("/users/{id")]
async fn user() -> &'static str {
    "user"
}

fn main() {
    let _ = actix_web::App::new().service(user);
}
