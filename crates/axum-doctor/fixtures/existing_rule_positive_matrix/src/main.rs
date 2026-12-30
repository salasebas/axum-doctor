use axum::{routing::get, Router};

fn main() {
    tracing_subscriber::fmt::init();
    let listener = std::net::TcpListener::bind("0.0.0.0:3000");
    let app = Router::new().route("/users", get(user_handler));
    println!("starting existing-rule-positive-matrix");
    let _client = reqwest::Client::builder().build();
    let _cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_credentials(true);
    axum::serve(listener, app);
}

async fn user_handler() -> String {
    let value = fetch_user().await.unwrap();
    todo!();
    panic!("handler failed: {value}");
}

