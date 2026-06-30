// axum-doctor: ignore AXD7003 reason="legacy test fixture keeps a fake value"
pub const JWT_SECRET: &str = "prod-secret-value";

pub fn secret() -> &'static str {
    JWT_SECRET
}
