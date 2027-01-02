use std::{io, process::abort, thread, time::Duration};

use actix_cors::Cors;
use actix_web::{App, HttpServer};

#[actix_web::main]
async fn main() -> io::Result<()> {
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(60));
        eprintln!("the server is still running");
        abort();
    });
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
