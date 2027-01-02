use actix_web::scope;

#[scope("/users/{id}")]
mod users {
    use actix_web::get;

    #[get("/posts/{id}")]
    pub async fn post() -> &'static str {
        "post"
    }
}

fn main() {
    let _ = actix_web::App::new().service(users::post);
}
