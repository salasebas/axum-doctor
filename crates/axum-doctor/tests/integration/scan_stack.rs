use std::process::Command;
use std::{env, fs};

use axum_doctor::{run_check, ScanOptions};

const DEPTH: &str = "AXUM_DOCTOR_TEST_PARENTHESES";

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn scan_nested_parentheses(depth: usize) -> TestResult {
    let project = tempfile::tempdir()?;
    let manifest = project.path().join("Cargo.toml");
    fs::write(
        &manifest,
        "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n[workspace]\n",
    )?;
    fs::write(
        project.path().join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n",
    )?;
    fs::create_dir(project.path().join("src"))?;
    let (open, close) = ("(".repeat(depth), ")".repeat(depth));
    fs::write(
        project.path().join("src/main.rs"),
        format!("fn main() {{ let _ = {open}dbg!(1){close}; }}\n"),
    )?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(manifest.try_into()?),
        workspace: true,
        offline: true,
        ..ScanOptions::default()
    })?;
    assert!(report.diagnostics.iter().any(|d| d.id == "AXD4004"));
    Ok(())
}

#[test]
fn deeply_nested_source_fits_in_the_scan_stack() -> TestResult {
    if let Ok(depth) = env::var(DEPTH) {
        return scan_nested_parentheses(depth.parse()?);
    }

    for (min_stack, depth) in [(None, "300"), (Some("268435456"), "3000")] {
        let mut scan = Command::new(env::current_exe()?);
        scan.args([
            "--exact",
            "scan_stack::deeply_nested_source_fits_in_the_scan_stack",
        ])
        .env(DEPTH, depth)
        .env_remove("RUST_MIN_STACK");
        if let Some(min_stack) = min_stack {
            scan.env("RUST_MIN_STACK", min_stack);
        }
        let output = scan.output()?;
        let scanned = String::from_utf8_lossy(&output.stdout).contains("1 passed");
        assert!(
            output.status.success() && scanned,
            "{min_stack:?}: {output:?}"
        );
    }
    Ok(())
}
