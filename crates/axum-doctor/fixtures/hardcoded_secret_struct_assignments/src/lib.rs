struct Credentials {
    api_key: &'static str,
}

pub fn credentials() {
    let mut config = Credentials {
        api_key: "AXUM_DOCTOR_TEST_SENTINEL_DO_NOT_USE",
    };
    config.api_key = "AXUM_DOCTOR_TEST_SENTINEL_DO_NOT_USE";
}
