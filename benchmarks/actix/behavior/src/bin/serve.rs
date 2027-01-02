use std::{env, io, process::abort, thread, time::Duration};

use actix_web::{web, App, HttpServer};

async fn hello() -> &'static str {
    "hello"
}

async fn panics() -> &'static str {
    panic!("the handler panicked")
}

fn stop_if_the_server_hangs() {
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(60));
        eprintln!("the server is still running");
        abort();
    });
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
    stop_if_the_server_hangs();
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
