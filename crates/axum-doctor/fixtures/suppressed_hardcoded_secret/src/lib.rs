// axum-doctor: ignore AXD7003 reason="legacy test fixture keeps a fake value"
pub const JWT_SECRET: &str = "AXUM_DOCTOR_TEST_SENTINEL_DO_NOT_USE";

pub fn secret() -> &'static str {
    JWT_SECRET
}
