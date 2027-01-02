mod private_cargo_home;

use std::fs;

use axum_doctor::{
    run_editor_check, DoctorError, EditorWorkspace, FileOverlay, ScanOptions, ScanReport,
};
use camino::Utf8PathBuf;
use tempfile::TempDir;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const DEBUG_MACRO: &str = "AXD4004";
const LEGACY_ROUTE: &str = "AXD2009";
const MISSING_LOCKFILE: &str = "AXD0003";
const DOCKER_DEBUG_BUILD: &str = "AXD11003";

const LOCKED_APP: &str = "version = 4\n\n\
    [[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\n \"axum\",\n]\n\n\
    [[package]]\nname = \"axum\"\n";

const CLEAN: &str = "fn main() {}\n";
const DEBUG: &str = "fn main() { dbg!(1); }\n";
const LEGACY_PATH: &str = "use axum::{routing::get, Router};\n\
    pub fn app() -> Router { Router::new().route(\"/users/:id\", get(show)) }\n\
    async fn show() {}\n";

struct Project {
    _dir: TempDir,
    root: Utf8PathBuf,
}

impl Project {
    fn new() -> TestResult<Self> {
        let dir = tempfile::tempdir()?;
        let root = Utf8PathBuf::try_from(dir.path().canonicalize()?)?;
        let project = Self { _dir: dir, root };
        project.write("Cargo.toml", &manifest("axum = '>=0.7'"))?;
        project.write("src/main.rs", CLEAN)?;
        project.lock_axum("0.8.0")?;
        Ok(project)
    }

    fn lock_axum(&self, version: &str) -> TestResult {
        self.write(
            "Cargo.lock",
            &format!(
                "{LOCKED_APP}version = \"{version}\"\n\
                 source = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            ),
        )
    }

    /// Replaces axum with a local package, which Cargo can resolve without a registry.
    fn use_local_axum(&self) -> TestResult {
        self.write_local_axum("0.8.0")?;
        self.write("axum/src/lib.rs", "")?;
        self.write("Cargo.toml", &manifest("axum = { path = 'axum' }"))?;
        self.write("Cargo.lock", &format!("{LOCKED_APP}version = \"0.8.0\"\n"))
    }

    fn write(&self, path: &str, text: &str) -> TestResult {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().ok_or("file without a parent")?)?;
        Ok(fs::write(path, text)?)
    }

    fn write_local_axum(&self, version: &str) -> TestResult {
        self.write(
            "axum/Cargo.toml",
            &format!("[package]\nname = 'axum'\nversion = '{version}'\nedition = '2021'\n"),
        )
    }

    fn configure(&self, toml: &str) -> TestResult {
        self.write("axum-doctor.toml", &format!("version = 1\n{toml}\n"))
    }

    fn options(&self) -> ScanOptions {
        ScanOptions {
            manifest_path: Some(self.root.join("Cargo.toml")),
            offline: true,
            ..ScanOptions::default()
        }
    }
}

fn manifest(dependencies: &str) -> String {
    format!(
        "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
         [dependencies]\n{dependencies}\n\
         [workspace]\nresolver = '2'\nexclude = ['axum']\n"
    )
}

fn main_overlay(text: &str) -> Vec<FileOverlay> {
    vec![FileOverlay::new("src/main.rs", text, "1")]
}

fn ids(report: &ScanReport) -> Vec<&str> {
    report.diagnostics.iter().map(|d| d.id.as_str()).collect()
}

fn assert_current(
    workspace: &EditorWorkspace,
    options: &ScanOptions,
    overlays: &[FileOverlay],
    expected: &[&str],
    case: &str,
) -> TestResult {
    let report = workspace.check(overlays.to_vec())?;
    assert_eq!(ids(&report), expected, "{case}");
    assert_eq!(
        report,
        run_editor_check(options, overlays.to_vec())?,
        "{case}"
    );
    Ok(())
}

fn load_error(options: &ScanOptions) -> TestResult<DoctorError> {
    match EditorWorkspace::load(options) {
        Ok(_) => Err("the workspace should not load".into()),
        Err(error) => Ok(error),
    }
}

#[test]
fn each_check_sees_current_overlays_and_files() -> TestResult {
    let project = Project::new()?;
    project.write(
        "axum-doctor.toml",
        &format!("[rules]\n{DOCKER_DEBUG_BUILD}.enabled = true\n"),
    )?;
    let options = project.options();
    let workspace = EditorWorkspace::load(&options)?;
    let check = |overlays: &[FileOverlay], expected: &[&str], case: &str| {
        assert_current(&workspace, &options, overlays, expected, case)
    };

    check(&[], &[], "saved source")?;
    check(&main_overlay(DEBUG), &[DEBUG_MACRO], "edit")?;
    check(&main_overlay("fn main( {"), &["AXD0008"], "syntax error")?;
    check(&main_overlay(CLEAN), &[], "revert")?;
    check(&main_overlay(DEBUG), &[DEBUG_MACRO], "repeated edit")?;
    check(&[], &[], "closed buffer")?;

    project.write("src/main.rs", DEBUG)?;
    check(&[], &[DEBUG_MACRO], "saved edit")?;
    check(&main_overlay(CLEAN), &[], "overlay hides saved edit")?;
    project.write("src/main.rs", CLEAN)?;
    check(&[], &[], "saved revert")?;

    project.write("src/admin.rs", "fn show() { dbg!(1); }\n")?;
    check(&[], &[DEBUG_MACRO], "new module")?;
    project.write(".ignore", "admin.rs\n")?;
    check(&[], &[], "ignored module")?;
    fs::remove_file(project.root.join(".ignore"))?;
    check(&[], &[DEBUG_MACRO], "module no longer ignored")?;
    fs::remove_file(project.root.join("src/admin.rs"))?;
    check(&[], &[], "deleted module")?;

    project.write("Dockerfile", "FROM rust\nRUN cargo build\n")?;
    check(&[], &[DOCKER_DEBUG_BUILD], "new Dockerfile")?;
    fs::remove_file(project.root.join("Dockerfile"))?;
    check(&[], &[], "deleted Dockerfile")?;
    Ok(())
}

#[test]
fn loaded_options_ignore_overlays_and_introduced_only_filters() -> TestResult {
    let project = Project::new()?;
    let options = ScanOptions {
        overlays: main_overlay(DEBUG),
        introduced_only: true,
        base_report: Some("absent.json".into()),
        changed_files: vec!["src/other.rs".into()],
        ..project.options()
    };
    let workspace = EditorWorkspace::load(&options)?;
    assert_current(&workspace, &options, &[], &[], "option overlay")?;
    assert_current(
        &workspace,
        &options,
        &main_overlay(DEBUG),
        &[DEBUG_MACRO],
        "check overlay",
    )
}

#[test]
fn each_check_reads_the_baseline() -> TestResult {
    let project = Project::new()?;
    let options = ScanOptions {
        baseline: Some("baseline.json".into()),
        ..project.options()
    };
    let workspace = EditorWorkspace::load(&options)?;
    let overlays = main_overlay(DEBUG);
    let assert_same_error = |expected: &str| -> TestResult {
        let error = workspace.check(overlays.clone()).err();
        assert_eq!(error, run_editor_check(&options, overlays.clone()).err());
        let message = error.ok_or("the check should fail")?.to_string();
        assert!(message.contains(expected), "{message}");
        Ok(())
    };

    assert_same_error("does not exist")?;
    project.write("baseline.json", "{")?;
    assert_same_error("failed to parse baseline")?;

    let write_baseline = |items: &str| {
        project.write(
            "baseline.json",
            &format!(
                r#"{{"version": 1, "created_at": "unix:0", "tool_version": "0.0.0", "items": [{items}]}}"#
            ),
        )
    };
    write_baseline("")?;
    assert_current(
        &workspace,
        &options,
        &overlays,
        &[DEBUG_MACRO],
        "empty baseline",
    )?;
    let fingerprint = workspace.check(overlays.clone())?.diagnostics[0]
        .fingerprint
        .clone();
    write_baseline(&format!(
        r#"{{"fingerprint": "{fingerprint}", "rule_id": "{DEBUG_MACRO}"}}"#
    ))?;
    assert_current(&workspace, &options, &overlays, &[], "matching baseline")
}

#[test]
fn configuration_and_cargo_changes_need_a_new_workspace() -> TestResult {
    let project = Project::new()?;
    let options = project.options();
    project.write("src/main.rs", &format!("{LEGACY_PATH}{DEBUG}"))?;
    let workspace = EditorWorkspace::load(&options)?;
    let assert_unchanged = |case: &str| -> TestResult {
        let report = workspace.check(Vec::new())?;
        assert_eq!(ids(&report), [LEGACY_ROUTE, DEBUG_MACRO], "{case}");
        Ok(())
    };
    let assert_reloaded = |expected: &[&str], case: &str| -> TestResult {
        let reloaded = EditorWorkspace::load(&options)?;
        assert_current(&reloaded, &options, &[], expected, case)
    };
    assert_unchanged("loaded")?;

    project.configure(&format!("[rules]\n{DEBUG_MACRO} = 'off'"))?;
    assert_unchanged("changed configuration")?;
    assert_reloaded(&[LEGACY_ROUTE], "changed configuration")?;

    project.lock_axum("0.7.0")?;
    assert_unchanged("changed dependency")?;
    assert_reloaded(&[], "changed dependency")?;

    project.write("Cargo.toml", "not a manifest")?;
    assert_unchanged("broken manifest")?;
    let error = load_error(&options)?;
    assert_eq!(error.exit_code(), 3, "{error}");
    Ok(())
}

#[test]
fn new_targets_and_lockfiles_need_a_new_workspace() -> TestResult {
    private_cargo_home::run("new_targets_and_lockfiles_need_a_new_workspace", || {
        let project = Project::new()?;
        let options = project.options();
        project.use_local_axum()?;
        fs::remove_file(project.root.join("src/main.rs"))?;
        project.write("src/lib.rs", "")?;
        fs::remove_file(project.root.join("Cargo.lock"))?;
        let workspace = EditorWorkspace::load(&options)?;
        fs::remove_file(project.root.join("Cargo.lock"))?;

        project.write("src/bin/admin.rs", CLEAN)?;
        assert_eq!(ids(&workspace.check(Vec::new())?), [""; 0]);
        let reloaded = EditorWorkspace::load(&options)?;
        assert_eq!(ids(&reloaded.check(Vec::new())?), [MISSING_LOCKFILE]);

        assert!(project.root.join("Cargo.lock").exists());
        let reloaded = EditorWorkspace::load(&options)?;
        assert_eq!(ids(&reloaded.check(Vec::new())?), [""; 0]);
        Ok(())
    })
}

#[test]
fn loading_verifies_a_locked_workspace_once() -> TestResult {
    private_cargo_home::run("loading_verifies_a_locked_workspace_once", || {
        let project = Project::new()?;
        project.use_local_axum()?;
        let options = ScanOptions {
            locked: true,
            ..project.options()
        };
        let workspace = EditorWorkspace::load(&options)?;
        assert_current(
            &workspace,
            &options,
            &main_overlay(DEBUG),
            &[DEBUG_MACRO],
            "current lock",
        )?;

        project.write_local_axum("0.8.1")?;
        assert_eq!(
            ids(&workspace.check(main_overlay(DEBUG))?),
            [DEBUG_MACRO],
            "a stale lock does not stop a loaded workspace"
        );
        let one_shot = run_editor_check(&options, Vec::new()).err();
        for error in [
            load_error(&options)?,
            one_shot.ok_or("the check should fail")?,
        ] {
            assert_eq!(error.exit_code(), 3, "{error}");
            assert!(error.to_string().contains("--locked"), "{error}");
        }
        Ok(())
    })
}

#[test]
fn loading_rejects_what_every_check_would_reject() -> TestResult {
    let project = Project::new()?;
    for config in [
        "profile = 'broken'",
        "mystery = true",
        "[paths]\ninclude = ['src/{a.rs']",
    ] {
        project.configure(config)?;
        let error = load_error(&project.options())?;
        assert_eq!(error.exit_code(), 2, "{config}: {error}");
        assert_eq!(
            Some(error),
            run_editor_check(&project.options(), Vec::new()).err(),
            "{config}"
        );
    }

    project.configure("")?;
    let options = ScanOptions {
        package: Some("absent".to_string()),
        ..project.options()
    };
    assert_eq!(
        Some(load_error(&options)?),
        run_editor_check(&options, Vec::new()).err()
    );
    Ok(())
}
