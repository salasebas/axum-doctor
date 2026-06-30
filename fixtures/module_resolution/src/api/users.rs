pub async fn list() -> &'static str {
    "users"
}

pub async fn create() -> &'static str {
    "created"
}

pub async fn detail() -> &'static str {
    "detail"
}

pub mod nested {
    pub async fn health() -> &'static str {
        "nested"
    }
}
