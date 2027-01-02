use argon2::{Argon2, PasswordHash, PasswordVerifier};

pub fn verify(password: &str, stored: &str) -> bool {
    PasswordHash::new(stored)
        .map(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
        .unwrap_or(false)
}

pub async fn store(password: String) -> String {
    bcrypt::hash(password, 12).unwrap_or_default()
}
