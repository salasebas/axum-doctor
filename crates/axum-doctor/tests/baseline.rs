#[path = "support/cargo_home.rs"]
mod cargo_home;

use std::fs;
use std::process::{Command, Output};

use assert_cmd::cargo::CommandCargoExt;
use camino::Utf8PathBuf;
use cargo_home::use_private_cargo_home;
use tempfile::TempDir;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Project {
    _dir: TempDir,
    root: Utf8PathBuf,
}

impl Project {
    fn new() -> TestResult<Self> {
        use_private_cargo_home();
        let dir = tempfile::tempdir()?;
        let root = Utf8PathBuf::try_from(dir.path().to_path_buf())?;
        fs::create_dir_all(root.join("axum/src"))?;
        fs::create_dir(root.join("src"))?;
        fs::write(
            root.join("axum/Cargo.toml"),
            "[package]\nname = 'axum'\nversion = '0.8.0'\nedition = '2021'\n",
        )?;
        fs::write(root.join("axum/src/lib.rs"), "")?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
             [dependencies]\naxum = { path = 'axum' }\n\
             [workspace]\nresolver = '2'\nexclude = ['axum']\n",
        )?;
        fs::write(root.join("src/main.rs"), "fn main() {}\n")?;
        Ok(Self { _dir: dir, root })
    }

    fn baseline(&self, operation: &str, output: &str) -> TestResult<Output> {
        Ok(Command::cargo_bin("cargo-axum-doctor")?
            .args(["baseline", operation, "--offline", "--manifest-path"])
            .arg(self.root.join("Cargo.toml"))
            .args(["--output", output])
            .output()?)
    }

    fn assert_fails(&self, output: &str, code: i32, expected: &str) -> TestResult {
        for operation in ["--check", "--prune"] {
            let run = self.baseline(operation, output)?;
            let stderr = String::from_utf8(run.stderr)?;
            assert_eq!(
                run.status.code(),
                Some(code),
                "{operation} {output}: {stderr}"
            );
            assert!(
                stderr.contains(expected),
                "{operation} {output} should report `{expected}`: {stderr}"
            );
        }
        Ok(())
    }
}

#[test]
fn unusable_baseline_fails_before_the_scan() -> TestResult {
    let project = Project::new()?;
    fs::write(project.root.join("malformed.json"), "{")?;
    fs::write(project.root.join("empty.json"), EMPTY_BASELINE)?;
    fs::write(project.root.join("axum-doctor.toml"), "version = 'broken'")?;

    for (file, expected) in [
        ("absent.json", "does not exist"),
        ("malformed.json", "failed to parse baseline"),
        ("empty.json", "axum-doctor.toml"),
    ] {
        project.assert_fails(file, 2, expected)?;
        project.assert_fails(project.root.join(file).as_str(), 2, expected)?;
    }
    Ok(())
}

#[test]
fn only_a_relative_baseline_needs_the_workspace_first() -> TestResult {
    let project = Project::new()?;
    fs::write(project.root.join("Cargo.toml"), "not a manifest")?;

    project.assert_fails("absent.json", 3, "failed to read Cargo metadata")?;
    project.assert_fails(
        project.root.join("absent.json").as_str(),
        2,
        "does not exist",
    )
}

#[test]
fn written_baseline_is_fresh_without_a_lockfile() -> TestResult {
    let project = Project::new()?;
    let absolute = project.root.join("baseline.json");

    for output in ["baseline.json", absolute.as_str()] {
        for operation in ["--write", "--check", "--prune"] {
            let lockfile = project.root.join("Cargo.lock");
            if lockfile.exists() {
                fs::remove_file(lockfile)?;
            }
            let run = project.baseline(operation, output)?;
            assert!(
                run.status.success(),
                "{operation} {output}: {}{}",
                String::from_utf8(run.stdout)?,
                String::from_utf8(run.stderr)?
            );
        }
        assert!(fs::read_to_string(&absolute)?.contains("AXD0003"));
    }
    Ok(())
}

const EMPTY_BASELINE: &str =
    r#"{"version": 1, "created_at": "unix:0", "tool_version": "0.0.0", "items": []}"#;
