#![forbid(unsafe_code)]

use std::process::ExitCode;

use web_doctor_core::Tool;

struct WebDoctor;

impl Tool for WebDoctor {
    const NAME: &'static str = "cargo-web-doctor";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const DISPLAY_NAME: &'static str = "web-doctor";
    const INFORMATION_URI: &'static str = env!("CARGO_PKG_REPOSITORY");
    const FINGERPRINT_KEY: &'static str = "webDoctorFingerprint";
    const PRUNE_COMMAND: &'static str = "cargo web-doctor baseline --prune";
}

fn main() -> ExitCode {
    web_doctor_engine::run_cli::<WebDoctor>(&[&axum_doctor::Axum])
}
