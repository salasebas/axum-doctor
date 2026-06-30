#![forbid(unsafe_code)]

fn main() -> std::process::ExitCode {
    axum_doctor::cli::run_cli()
}
