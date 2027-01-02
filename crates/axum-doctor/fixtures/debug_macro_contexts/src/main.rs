use axum::{routing::get, Router};

mod admin;
mod tests;
#[cfg(test)]
mod checks;

const SNIPPET: &str = "dbg!(example)";

fn main() {
    // dbg!(listener);
    admin::run();
    tests::run();
    let _ = Router::new().route("/health", get(ready));
}

async fn ready() -> &'static str {
    std::dbg!(SNIPPET)
}

#[cfg(test)]
mod unit {
    #[test]
    fn debugs() {
        dbg!("test output");
    }
}
