use std::env;

use clap::Parser;

#[derive(Parser)]
pub struct Options {
    #[arg(long, env = "ADMIN_TOKEN", default_value = "change-me")]
    pub admin_token: String,
    #[arg(long, env = "SESSION_SECRET")]
    pub session_secret: String,
}

pub fn jwt_secret() -> String {
    env::var("JWT_SECRET").unwrap_or_else(|_| "change-me".to_string())
}

pub fn required_jwt_secret() -> Result<String, env::VarError> {
    env::var("JWT_SECRET")
}
