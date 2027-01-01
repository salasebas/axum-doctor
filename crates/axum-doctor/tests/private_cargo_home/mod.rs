use std::env;
use std::process::Command;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const CHILD: &str = "AXUM_DOCTOR_TEST_PRIVATE_CARGO_HOME";

/// Runs `check` in a child process of the test named `test`, with an empty `CARGO_HOME`.
///
/// Library calls pass this process's environment to Cargo, whose resolver otherwise waits for
/// every other Cargo command that uses the same package cache.
pub fn run(test: &str, check: fn() -> TestResult) -> TestResult {
    if env::var_os(CHILD).is_some() {
        return check();
    }
    let home = tempfile::tempdir()?;
    let output = Command::new(env::current_exe()?)
        .args(["--exact", test])
        .env(CHILD, "1")
        .env("CARGO_HOME", home.path())
        .env("CARGO_TARGET_DIR", env!("CARGO_TARGET_TMPDIR"))
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{test}: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
