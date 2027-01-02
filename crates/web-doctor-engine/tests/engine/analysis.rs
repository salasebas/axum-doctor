use std::fs;
use std::thread;

use camino::Utf8PathBuf;
use web_doctor_core::{DoctorReport, Tool};
use web_doctor_engine::{Analyzer, CheckOptions, DoctorResult, Framework, LoadedWorkspace};

use crate::framework::{MINI, TINY};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct TestDoctor;

impl Tool for TestDoctor {
    const NAME: &'static str = "cargo-test-doctor";
    const VERSION: &'static str = "1.0.0";
    const DISPLAY_NAME: &'static str = "test-doctor";
    const INFORMATION_URI: &'static str = "https://example.org";
    const FINGERPRINT_KEY: &'static str = "testDoctorFingerprint";
    const PRUNE_COMMAND: &'static str = "cargo test-doctor baseline --prune";
}

/// A workspace with a lockfile. Each package has its name, its dependencies and its source.
struct Workspace {
    _directory: tempfile::TempDir,
    root: Utf8PathBuf,
}

const LOCKED: [(&str, &str); 3] = [
    ("mini-web", "0.3.1"),
    ("reqwest", "0.12.0"),
    ("tiny-web", "1.4.0"),
];
const TINY_APP: (&str, &str, &str) = (
    "tiny-app",
    "tiny-web = '1'",
    "#[tiny_route(\"/a\")]\nasync fn a() { todo!() }\nfn unused() { todo!() }\nfn main() { dbg!(1); }\n",
);
const MINI_APP: (&str, &str, &str) = (
    "mini-app",
    "mini-web = '0.3'",
    "#[mini_route(\"/b\")]\nasync fn b() { todo!() }\nfn main() { dbg!(1); }\n",
);
const WORKER: (&str, &str, &str) = ("worker", "", "fn main() { dbg!(1); }\n");

impl Workspace {
    fn new(packages: &[(&str, &str, &str)]) -> TestResult<Self> {
        let directory = tempfile::tempdir()?;
        let root = Utf8PathBuf::try_from(directory.path().canonicalize()?)?;
        let mut lock = String::from("version = 4\n");
        for (name, dependencies, source) in packages {
            fs::create_dir_all(root.join(name).join("src"))?;
            fs::write(root.join(name).join("src/main.rs"), source)?;
            fs::write(
                root.join(name).join("Cargo.toml"),
                format!("[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '2021'\n[dependencies]\n{dependencies}\n"),
            )?;
            let names = dependencies
                .lines()
                .filter_map(|line| line.split(' ').next())
                .collect::<Vec<_>>();
            lock.push_str(&format!(
                "[[package]]\nname = '{name}'\nversion = '0.1.0'\ndependencies = {names:?}\n"
            ));
        }
        for (name, version) in LOCKED {
            lock.push_str(&format!(
                "[[package]]\nname = '{name}'\nversion = '{version}'\n\
                 source = 'registry+https://github.com/rust-lang/crates.io-index'\n\
                 checksum = '{}'\n",
                "0".repeat(64)
            ));
        }
        fs::write(root.join("Cargo.lock"), lock)?;
        let members = packages.iter().map(|(name, ..)| *name).collect::<Vec<_>>();
        fs::write(
            root.join("Cargo.toml"),
            format!("[workspace]\nresolver = '2'\nmembers = {members:?}\n"),
        )?;
        Ok(Self {
            _directory: directory,
            root,
        })
    }

    fn options(&self) -> CheckOptions {
        CheckOptions {
            manifest_path: Some(self.root.join("Cargo.toml")),
            offline: true,
            ..CheckOptions::default()
        }
    }
}

fn findings(report: &DoctorReport<TestDoctor>) -> Vec<String> {
    report
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let span = diagnostic.span.as_ref();
            let position = span.map(|span| format!("{}:{}", span.file, span.line));
            format!("{} {}", diagnostic.id, position.unwrap_or_default())
        })
        .collect()
}

#[test]
fn a_framework_reports_its_handlers_next_to_the_shared_rules() -> TestResult {
    let workspace = Workspace::new(&[TINY_APP, WORKER])?;
    let analyzer = Analyzer::new(&[&TINY]);

    let selected = analyzer.check::<TestDoctor>(&workspace.options())?;
    assert_eq!(
        findings(&selected),
        [
            "TNY001 tiny-app/src/main.rs:2",
            "AXD4004 tiny-app/src/main.rs:4"
        ]
    );

    let all = analyzer.check::<TestDoctor>(&CheckOptions {
        workspace: true,
        ..workspace.options()
    })?;
    assert_eq!(
        findings(&all),
        [
            "TNY001 tiny-app/src/main.rs:2",
            "AXD4004 tiny-app/src/main.rs:4",
            "AXD4004 worker/src/main.rs:1"
        ]
    );
    Ok(())
}

#[test]
fn two_frameworks_share_one_report_and_report_shared_rules_once() -> TestResult {
    let workspace = Workspace::new(&[MINI_APP, TINY_APP, WORKER])?;
    let analyzer = Analyzer::new(&[&TINY, &MINI]);

    let report = analyzer.check::<TestDoctor>(&workspace.options())?;
    assert_eq!(
        findings(&report),
        [
            "MIN001 mini-app/src/main.rs:2",
            "AXD4004 mini-app/src/main.rs:3",
            "TNY001 tiny-app/src/main.rs:2",
            "AXD4004 tiny-app/src/main.rs:4"
        ]
    );
    Ok(())
}

#[test]
fn checks_without_handlers_report_each_package_for_one_framework() -> TestResult {
    let source = "async fn fetch() { let _ = reqwest::get(URL).await?.text().await?; }\n\
        async fn save(pool: Pool) { let tx = pool.begin().await?; client.post(URL).send().await?; tx.commit().await?; }\n\
        fn main() {}\n";
    let workspace = Workspace::new(&[
        (
            "both",
            "mini-web = '0.3'\nreqwest = '0.12'\ntiny-web = '1'",
            source,
        ),
        ("helper", "reqwest = '0.12'", source),
        ("mini-app", "mini-web = '0.3'\nreqwest = '0.12'", source),
        ("tiny-app", "reqwest = '0.12'\ntiny-web = '1'", source),
    ])?;
    let options = CheckOptions {
        workspace: true,
        ..workspace.options()
    };

    let owners = |analyzer: Analyzer| -> TestResult<Vec<String>> {
        let report = analyzer.check::<TestDoctor>(&options)?;
        let mut owners = report
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.id.ends_with("02") || diagnostic.id.ends_with("03"))
            .map(|diagnostic| {
                let package = diagnostic.package.as_deref().unwrap_or_default();
                format!("{package} {}", diagnostic.id)
            })
            .collect::<Vec<_>>();
        owners.sort();
        owners.dedup();
        Ok(owners)
    };
    assert_eq!(
        owners(Analyzer::new(&[&TINY, &MINI]))?,
        [
            "both TNY002",
            "both TNY003",
            "helper TNY002",
            "helper TNY003",
            "mini-app MIN002",
            "mini-app MIN003",
            "tiny-app TNY002",
            "tiny-app TNY003",
        ]
    );
    assert_eq!(
        owners(Analyzer::new(&[&MINI]))?,
        [
            "both MIN002",
            "both MIN003",
            "helper MIN002",
            "helper MIN003",
            "mini-app MIN002",
            "mini-app MIN003",
            "tiny-app MIN002",
            "tiny-app MIN003",
        ]
    );
    Ok(())
}

#[test]
fn checks_do_not_parse_on_the_calling_thread() -> TestResult {
    let (open, close) = ("(".repeat(300), ")".repeat(300));
    let source = format!("fn main() {{ let _ = {open}dbg!(1){close}; }}\n");
    let workspace = Workspace::new(&[("tiny-app", "tiny-web = '1'", &source)])?;
    let options = workspace.options();
    let analyzer = Analyzer::new(&[&TINY]);

    let check = || analyzer.check::<TestDoctor>(&options);
    let check_for_editor = || analyzer.check_for_editor::<TestDoctor>(&options);
    let check_loaded = || LoadedWorkspace::load(&analyzer, options.clone())?.check(&[]);
    let checks: [&(dyn Fn() -> DoctorResult<DoctorReport<TestDoctor>> + Sync); 3] =
        [&check, &check_for_editor, &check_loaded];
    for check in checks {
        let report = thread::scope(|scope| {
            thread::Builder::new()
                .stack_size(512 * 1024)
                .spawn_scoped(scope, check)?
                .join()
                .map_err(|_| std::io::Error::other("the scan panicked"))
        })??;
        assert_eq!(findings(&report), ["AXD4004 tiny-app/src/main.rs:1"]);
    }
    Ok(())
}

#[test]
fn packages_record_the_version_of_each_framework() -> TestResult {
    let workspace = Workspace::new(&[MINI_APP, TINY_APP, WORKER])?;
    let (project, _) = Analyzer::new(&[&TINY, &MINI]).load_project(&workspace.options())?;
    let versions = project
        .workspace
        .packages
        .iter()
        .map(|package| {
            [&TINY, &MINI].map(|framework| {
                package
                    .framework_version(framework.dependency())
                    .map(ToString::to_string)
            })
        })
        .collect::<Vec<_>>();
    let version = |version: &str| Some(version.to_owned());
    assert_eq!(
        versions,
        [
            [None, version("0.3.1")],
            [version("1.4.0"), None],
            [None, None]
        ]
    );
    assert_eq!(
        project.workspace.selected_packages,
        ["mini-app", "tiny-app"]
    );
    Ok(())
}

#[test]
fn a_workspace_without_an_app_names_every_framework() -> TestResult {
    let workspace = Workspace::new(&[WORKER])?;
    let analyzer = Analyzer::new(&[&TINY, &MINI]);
    let report = analyzer.check::<TestDoctor>(&workspace.options())?;
    assert_eq!(findings(&report), ["AXD0001 "]);
    assert_eq!(
        report.diagnostics[0].message,
        "No workspace member depends directly on `tiny-web` or `mini-web`."
    );
    Ok(())
}

#[test]
fn the_catalog_lists_every_rule_once_by_category() {
    let analyzer = Analyzer::new(&[&TINY, &MINI]);
    let ids = analyzer
        .catalog()
        .rules()
        .iter()
        .map(|rule| rule.id)
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "AXD0001", "AXD0003", "AXD0006", "AXD0008", "AXD0007", "AXD4004", "TNY003", "MIN003",
            "TNY002", "MIN002", "TNY001", "MIN001", "AXD9002"
        ]
    );
}
