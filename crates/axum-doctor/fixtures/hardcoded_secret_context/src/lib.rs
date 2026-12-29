mod r#shared;

const SESSION_TOKEN_HEADER: &str = "x-session-token";
const TOKEN_URL: &str = "https://auth.invalid/session";
const TOKEN_PREFIX: &str = "wqx";
const TOKEN_FORMAT_ERROR: &str = "The session token format is invalid.";

#[cfg(test)]
mod fixtures {
    const API_KEY: &str = "inline-fixture";
}

const ACCESS_TOKEN_HEADER: &str = "SYNTHETIC_7vL92";

#[path = "../src/tests"]
mod api {
    #[path = "requests.rs"]
    mod client;
}

#[path = "shared.rs"]
mod alias;

#[cfg(test)]
mod test_helpers;
