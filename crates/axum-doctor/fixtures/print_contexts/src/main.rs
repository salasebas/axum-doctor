use axum::{routing::get, serve, Router};

mod admin;
mod tests;
#[cfg(test)]
mod checks;

const SNIPPET: &str = "println!(example) and dbg!(example)";

#[tokio::main]
async fn main() -> Result<(), Error> {
    tracing_subscriber::fmt::init();
    match std::env::args().nth(1).as_deref() {
        Some("--version") => println!("print-contexts 0.1.0"),
        Some("admin") => admin::run(),
        Some("report") => cli::report(),
        Some("tests") => tests::run(),
        Some("serve") => run_server().await?,
        _ => eprintln!("usage: print-contexts serve | admin"),
    }
    Ok(())
}

async fn run_server() -> Result<(), Error> {
    if std::env::var_os("SHOW_BANNER").is_some() {
        println!("intentional banner");
    }
    // println!("listening"); dbg!(listener);
    println!("listening");
    if let Err(error) = serve(listener, app())
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        eprintln!("server failed: {error}");
    }
    Ok(())
}

async fn shutdown_signal() {
    tokio::signal::ctrl_c().await.ok();
    eprintln!("shutting down");
}

fn app() -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .fallback(not_found)
        .layer(TraceLayer::new_for_http())
        .layer(SetRequestIdLayer::new())
        .layer(PropagateRequestIdLayer::new())
        .layer(TimeoutLayer::new(std::time::Duration::from_secs(30)))
        .layer(DefaultBodyLimit::max(1024))
}

async fn health() -> &'static str {
    println!("checking health");
    SNIPPET
}

async fn ready() -> &'static str {
    let status = std::dbg!("ready");
    eprintln! {
        "status {status}"
    };
    status
}

async fn not_found() -> &'static str {
    #[cfg(test)]
    println!("test request");
    "not found"
}

mod cli {
    #[cfg(test)]
    use axum::serve as run_command;

    pub fn report() {
        println!("report ready");
        run_command();
        println!("done");
        shutdown_signal();
    }

    fn run_command() {}

    fn shutdown_signal() {
        println!("server stopped");
    }
}

mod metrics {
    pub async fn launch() {
        axum::serve(listener(), super::app()).await;
        println!("metrics server stopped")
    }
}

#[cfg(test)]
mod unit {
    use axum::serve;

    #[test]
    fn prints() {
        println!("test output");
        dbg!("test output");
    }
}
