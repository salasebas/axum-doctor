pub fn api_token_from_environment() -> Result<String, String> {
    std::env::var("API_TOKEN").map_err(|_| "API_TOKEN is required".to_owned())
}

pub const JWT_REDIS_REVOKED_TOKENS_KEY: &str = "revoked-token-namespace";
