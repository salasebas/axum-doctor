use std::io;

use actix_behavior::exit_if_still_running_after_a_minute;
use actix_cors::Cors;
use actix_web::{App, HttpServer};

#[actix_web::main]
async fn main() -> io::Result<()> {
    exit_if_still_running_after_a_minute();
    HttpServer::new(|| {
        App::new().wrap(
            Cors::default()
                .allow_any_origin()
                .send_wildcard()
                .supports_credentials(),
        )
    })
    .bind(("127.0.0.1", 0))?
    .run()
    .await
}
