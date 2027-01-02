use std::{env, io};

use actix_behavior::exit_if_still_running_after_a_minute;
use actix_web::{web, App, HttpServer};

async fn hello() -> &'static str {
    "hello"
}

async fn panics() -> &'static str {
    panic!("the handler panicked")
}

async fn serve() -> io::Result<()> {
    let pattern = env::args().nth(2).unwrap_or_else(|| "/".to_owned());
    let server = HttpServer::new(move || {
        let app = App::new()
            .route(&pattern, web::get().to(hello))
            .route("/panic", web::get().to(panics));
        eprintln!("App built");
        app
    })
    .workers(2)
    .bind(("127.0.0.1", 0))?;
    eprintln!("listening on {}", server.addrs()[0]);
    server.run().await
}

fn main() -> io::Result<()> {
    exit_if_still_running_after_a_minute();
    if env::args().nth(1).as_deref() == Some("tokio") {
        tokio_main()
    } else {
        actix_main()
    }
}

#[actix_web::main]
async fn actix_main() -> io::Result<()> {
    serve().await
}

#[tokio::main]
async fn tokio_main() -> io::Result<()> {
    serve().await
}
