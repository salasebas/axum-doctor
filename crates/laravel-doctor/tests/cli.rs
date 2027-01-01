use assert_cmd::cargo::cargo_bin_cmd;

#[test]
fn direct_invocation_accepts_trailing_optional_parameters() {
    cargo_bin_cmd!("cargo-laravel-doctor")
        .args(["check", "/archive/{year}/{month?}"])
        .assert()
        .success()
        .stdout("");
}

#[test]
fn cargo_invocation_reports_every_finding_and_keeps_the_failure_status() {
    cargo_bin_cmd!("cargo-laravel-doctor")
        .args([
            "laravel-doctor",
            "check",
            "/archive/{year?}/summary",
            "/users/{id?}/{post}",
            "/health",
        ])
        .assert()
        .code(1)
        .stdout(concat!(
            "LRV2001: Required segment `summary` follows `{year?}` in `/archive/{year?}/summary`.\n",
            "  help: Move all required segments before the optional parameters.\n",
            "LRV2001: Required segment `{post}` follows `{id?}` in `/users/{id?}/{post}`.\n",
            "  help: Move all required segments before the optional parameters.\n",
        ));
}

#[test]
fn rejects_missing_or_empty_patterns_and_unknown_commands() {
    for args in [vec!["check"], vec!["check", ""], vec!["scan", "/"]] {
        cargo_bin_cmd!("cargo-laravel-doctor")
            .args(args)
            .assert()
            .code(2)
            .stdout("");
    }
}

#[test]
fn help_and_version_identify_the_cargo_command() -> Result<(), Box<dyn std::error::Error>> {
    let help = cargo_bin_cmd!("cargo-laravel-doctor")
        .args(["laravel-doctor", "--help"])
        .assert()
        .success();
    let text = std::str::from_utf8(&help.get_output().stdout)?;
    assert!(text.contains("Usage: cargo laravel-doctor"));
    assert!(text.contains("check"));
    cargo_bin_cmd!("cargo-laravel-doctor")
        .arg("--version")
        .assert()
        .success()
        .stdout(concat!(
            "cargo-laravel-doctor ",
            env!("CARGO_PKG_VERSION"),
            "\n"
        ));
    Ok(())
}

#[test]
fn closing_the_pipe_early_keeps_the_failure_status() -> Result<(), Box<dyn std::error::Error>> {
    let (reader, writer) = std::io::pipe()?;
    drop(reader);
    let output = std::process::Command::new(assert_cmd::cargo::cargo_bin!("cargo-laravel-doctor"))
        .args(["check", "/archive/{year?}/summary"])
        .stdout(writer)
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8(output.stderr)?, "");
    Ok(())
}
