use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::JsonReport;
use tempfile::TempDir;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const CHECKSUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const LEGACY_ROUTE: &str = "AXD2009";
const ROUTES: &str = "use axum::{routing::get, Router};\n\
    pub fn app() -> Router { Router::new().route(\"/users/:id\", get(show)) }\n\
    async fn show() {}\n";

/// A workspace whose crates.io dependencies exist only in a vendor directory.
struct Project {
    dir: TempDir,
}

impl Project {
    fn new() -> TestResult<Self> {
        let project = Self {
            dir: tempfile::tempdir()?,
        };
        project.write(
            "ws/Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['zeta', 'alpha']\n",
        )?;
        for member in ["zeta", "alpha"] {
            project.write(&format!("ws/{member}/src/lib.rs"), ROUTES)?;
        }
        project.write(
            "ws/zeta/Cargo.toml",
            &manifest("zeta", "axum = '0.7'\nalpha = { path = '../alpha' }"),
        )?;
        project.write(
            "ws/alpha/Cargo.toml",
            &manifest(
                "alpha",
                "axum = '0.7'\n\
                 tokio = '1'\n\
                 tokio-old = { package = 'tokio', version = '0.2', optional = true }",
            ),
        )?;
        project.replace("ws/alpha/Cargo.toml", "'0.1.0'", "'0.1.0-dev'")?;
        for (name, version) in [
            ("axum", "0.7.9"),
            ("axum", "0.8.9"),
            ("tokio", "0.2.25"),
            ("tokio", "1.52.0"),
            ("helper", "1.0.0"),
        ] {
            let root = format!("vendor/{name}-{version}");
            project.write_crate(&root, name, version)?;
            project.write(
                &format!("{root}/.cargo-checksum.json"),
                &format!(r#"{{"files":{{}},"package":"{CHECKSUM}"}}"#),
            )?;
        }
        project.vendor_dependencies()?;
        project.lock()?;
        Ok(project)
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn write(&self, path: &str, text: &str) -> TestResult {
        let path = self.path(path);
        fs::create_dir_all(path.parent().ok_or("file without a parent")?)?;
        Ok(fs::write(path, text)?)
    }

    fn write_crate(&self, root: &str, name: &str, version: &str) -> TestResult {
        let mut manifest =
            format!("[package]\nname = '{name}'\nversion = '{version}'\nedition = '2021'\n");
        if name == "axum" {
            manifest.push_str(
                "[features]\nmacros = ['helper']\n\
                 [dependencies]\nhelper = { version = '1', optional = true }\n",
            );
        }
        self.write(&format!("{root}/Cargo.toml"), &manifest)?;
        self.write(&format!("{root}/src/lib.rs"), "")
    }

    fn replace(&self, path: &str, from: &str, to: &str) -> TestResult {
        let text = fs::read_to_string(self.path(path))?;
        assert!(text.contains(from), "{path} does not contain {from}");
        self.write(path, &text.replace(from, to))
    }

    fn append(&self, path: &str, text: &str) -> TestResult {
        let original = fs::read_to_string(self.path(path)).unwrap_or_default();
        self.write(path, &format!("{original}{text}"))
    }

    /// Keeps the registry index without any crate, like a Cargo cache before a download.
    fn remove_crates(&self) -> TestResult {
        let helper = r#"{"name":"helper","req":"^1","features":[],"optional":true,"default_features":true,"target":null,"kind":"normal"}"#;
        let macros = r#""macros":["helper"]"#;
        for (path, name, versions, dependencies, features) in [
            ("ax/um", "axum", &["0.7.9", "0.8.9"][..], helper, macros),
            ("to/ki", "tokio", &["0.2.25", "1.52.0", "1.53.0"], "", ""),
            ("he/lp", "helper", &["1.0.0"], "", ""),
        ] {
            let entries = versions
                .iter()
                .map(|version| {
                    format!(
                        r#"{{"name":"{name}","vers":"{version}","deps":[{dependencies}],"cksum":"{CHECKSUM}","features":{{{features}}},"yanked":false}}"#
                    )
                })
                .collect::<Vec<_>>();
            self.write(
                &format!("registry/index/{path}/{name}"),
                &entries.join("\n"),
            )?;
        }
        self.write(
            "home/config.toml",
            &format!(
                "[source.crates-io]\nreplace-with = 'local'\n\
                 [source.local]\nlocal-registry = {:?}\n",
                self.path("registry")
            ),
        )
    }

    fn vendor_dependencies(&self) -> TestResult {
        self.write(
            "home/config.toml",
            &format!(
                "[source.crates-io]\nreplace-with = 'vendored'\n\
                 [source.vendored]\ndirectory = {:?}\n",
                self.path("vendor")
            ),
        )
    }

    /// Leaves an empty `CARGO_HOME`, so Cargo cannot resolve anything offline.
    fn disconnect(&self) -> TestResult {
        fs::remove_dir_all(self.path("home"))?;
        Ok(fs::create_dir(self.path("home"))?)
    }

    fn command(&self, mut command: Command, args: &[&str]) -> TestResult<Output> {
        Ok(command
            .args(args)
            .current_dir(self.path("ws"))
            .env("CARGO_HOME", self.path("home"))
            .env_remove("CARGO_RESOLVER_LOCKFILE_PATH")
            .output()?)
    }

    fn cargo(&self, args: &[&str]) -> TestResult<Output> {
        self.command(cargo(), args)
    }

    fn lock(&self) -> TestResult {
        let output = self.cargo(&["generate-lockfile", "--offline"])?;
        assert!(output.status.success(), "{}", stderr(&output));
        Ok(())
    }

    /// Commits `repo` with the tags `v1` and `v2` and returns its URL.
    fn commit_repository(&self) -> TestResult<String> {
        for args in [
            &["init", "--quiet"][..],
            &["add", "."],
            &["commit", "--quiet", "--message", "Initial"],
            &["tag", "v1"],
            &["tag", "v2"],
        ] {
            self.git(args)?;
        }
        let path = self.path("repo").display().to_string().replace('\\', "/");
        Ok(format!("file:///{}", path.trim_start_matches('/')))
    }

    fn git(&self, args: &[&str]) -> TestResult {
        let status = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(self.path("repo"))
            .status()?;
        assert!(status.success(), "git {args:?}");
        Ok(())
    }

    /// Cargo fetches even a local repository only when it is online.
    fn lock_with_git(&self) -> TestResult {
        let mut cargo = cargo();
        cargo.env("CARGO_NET_OFFLINE", "false");
        let output = self.command(cargo, &["generate-lockfile"])?;
        assert!(output.status.success(), "{}", stderr(&output));
        Ok(())
    }

    fn doctor(&self, args: &[&str]) -> TestResult<Output> {
        self.command(Command::cargo_bin("cargo-axum-doctor")?, args)
    }

    fn check(&self, args: &[&str]) -> TestResult<Output> {
        self.doctor(&[&["check", "--format", "json", "--fail-on", "off"], args].concat())
    }

    fn metadata(&self, flags: &[&str]) -> TestResult<Output> {
        self.cargo(&[&["metadata", "--format-version", "1"], flags].concat())
    }

    fn resolved_axum_08_members(&self, flags: &[&str]) -> TestResult<Vec<String>> {
        let output = self.metadata(flags)?;
        assert!(output.status.success(), "{}", stderr(&output));
        let metadata: cargo_metadata::Metadata = serde_json::from_slice(&output.stdout)?;
        let graph = metadata.resolve.as_ref().ok_or("missing Cargo graph")?;
        let mut members = Vec::new();
        for member in metadata.workspace_packages() {
            if graph[&member.id].deps.iter().any(|dep| {
                let package = &metadata[&dep.pkg];
                package.name == "axum" && (package.version.major, package.version.minor) == (0, 8)
            }) {
                members.push(member.name.to_string());
            }
        }
        members.sort();
        Ok(members)
    }

    fn lockfile(&self) -> TestResult<String> {
        Ok(fs::read_to_string(self.path("ws/Cargo.lock"))?)
    }

    fn lock_bytes(&self) -> Option<Vec<u8>> {
        fs::read(self.path("ws/Cargo.lock")).ok()
    }

    /// Makes the lock stale in a way that only the registry can explain.
    fn require_unlocked_feature(&self) -> TestResult {
        self.replace(
            "ws/zeta/Cargo.toml",
            "axum = '0.7'",
            "axum = { version = '0.7', features = ['macros'] }",
        )
    }

    fn patch_transitive_helper(&self) -> TestResult {
        self.require_unlocked_feature()?;
        self.write_crate("fork", "helper", "1.0.1")?;
        self.append(
            "ws/Cargo.toml",
            "[patch.crates-io]\nhelper = { path = '../fork' }\n",
        )?;
        self.lock()
    }

    fn restore_lock(&self, lock: Option<&[u8]>) -> TestResult {
        let path = self.path("ws/Cargo.lock");
        match lock {
            Some(lock) => fs::write(path, lock)?,
            None => fs::remove_file(path)?,
        }
        Ok(())
    }
}

fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

/// A second axum dependency, which Cargo ignores when that axum has no library.
fn windows_axum(source: &str) -> String {
    format!(
        "[target.'cfg(windows)'.dev-dependencies]\n\
         other = {{ package = 'axum', {source} }}\n"
    )
}

fn manifest(name: &str, dependencies: &str) -> String {
    format!(
        "[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '2021'\n\
         [dependencies]\n{dependencies}\n"
    )
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Members with an axum 0.7 path, which is a finding only when they resolve axum 0.8.
fn axum_08_members(output: &Output) -> TestResult<Vec<String>> {
    assert!(output.status.success(), "{}", stderr(output));
    let report: JsonReport = serde_json::from_slice(&output.stdout)?;
    let mut members = report
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.id == LEGACY_ROUTE)
        .filter_map(|diagnostic| diagnostic.package)
        .collect::<Vec<_>>();
    members.sort();
    Ok(members)
}

fn assert_cargo_error(
    project: &Project,
    output: &Output,
    flags: &[&str],
    case: &str,
) -> TestResult {
    let cargo = project.metadata(flags)?;
    assert!(!cargo.status.success(), "{case}: cargo resolved the graph");
    assert_eq!(output.status.code(), Some(3), "{case}: {}", stderr(output));
    let expected = format!(
        "failed to read Cargo metadata: `cargo metadata` exited with an error: {}",
        stderr(&cargo)
    );
    assert!(
        stderr(output).contains(expected.trim_end()),
        "{case}: {}\nexpected {expected}",
        stderr(output)
    );
    Ok(())
}

#[test]
fn current_lock_needs_no_registry() -> TestResult {
    let project = Project::new()?;
    project.append("ws/Cargo.toml", "[patch.crates-io]\n")?;
    let resolved = project.resolved_axum_08_members(&["--offline"])?;
    let lock = project.lockfile()?;

    project.disconnect()?;
    project.write("ws/axum-doctor.toml", "[rules]\nAXD12001 = 'error'\n")?;
    let output = project.check(&["--offline"])?;
    assert!(stderr(&output).contains("ignoring retired rule `AXD12001`"));
    assert!(resolved.is_empty());
    assert_eq!(axum_08_members(&output)?, resolved);
    assert_eq!(project.lockfile()?, lock);
    for operation in ["--write", "--check"] {
        let args = ["baseline", operation, "--offline", "--output", "new.json"];
        let output = project.doctor(&args)?;
        assert!(output.status.success(), "{}", stderr(&output));
    }

    for path in ["ws/zeta/Cargo.toml", "ws/alpha/Cargo.toml"] {
        project.replace(path, "axum = '0.7'", "axum = '0.8'")?;
    }
    project.vendor_dependencies()?;
    project.lock()?;
    project.disconnect()?;
    let output = project.check(&["--offline"])?;
    assert_eq!(axum_08_members(&output)?, ["alpha", "zeta"]);
    Ok(())
}

#[path = "cargo_discovery/patches.rs"]
mod patches;

struct Case {
    name: &'static str,
    change: fn(&Project) -> TestResult,
    /// Members that Cargo resolves to axum 0.8, or `None` when Cargo rejects the workspace.
    axum_08: Option<&'static [&'static str]>,
}

const fn case(
    name: &'static str,
    axum_08: Option<&'static [&'static str]>,
    change: fn(&Project) -> TestResult,
) -> Case {
    Case {
        name,
        change,
        axum_08,
    }
}

const NONE: Option<&[&str]> = Some(&[]);

const STALE_LOCKS: &[Case] = &[
    case("missing lock", NONE, |p| {
        Ok(fs::remove_file(p.path("ws/Cargo.lock"))?)
    }),
    case("unreadable lock", None, |p| {
        p.append("ws/Cargo.lock", "<<<<<<< HEAD\n")
    }),
    case("lock without a version", NONE, |p| {
        p.replace("ws/Cargo.lock", "version = 4\n", "")
    }),
    case("unknown lock version", None, |p| {
        p.replace("ws/Cargo.lock", "version = 4\n", "version = 99\n")
    }),
    case("new member", NONE, |p| {
        p.replace("ws/Cargo.toml", "'zeta'", "'zeta', 'beta'")?;
        p.write("ws/beta/src/lib.rs", ROUTES)?;
        p.write("ws/beta/Cargo.toml", &manifest("beta", "axum = '0.7'"))
    }),
    case("removed member", NONE, |p| {
        p.replace("ws/Cargo.toml", "'zeta', ", "")
    }),
    case("path to a copy of a member", None, |p| {
        p.write_crate("copy", "alpha", "0.1.0-dev")?;
        p.replace("ws/zeta/Cargo.toml", "'../alpha'", "'../../copy'")
    }),
    case("changed member version", NONE, |p| {
        p.replace("ws/zeta/Cargo.toml", "'0.1.0'", "'0.2.0'")
    }),
    case("new dependency", NONE, |p| {
        p.append("ws/zeta/Cargo.toml", "helper = '1'\n")
    }),
    case("removed dependency", NONE, |p| {
        p.replace("ws/alpha/Cargo.toml", "tokio = '1'\n", "")
    }),
    case("unsatisfied requirement", Some(&["zeta"]), |p| {
        p.replace("ws/zeta/Cargo.toml", "axum = '0.7'", "axum = '0.8'")
    }),
    case("different source", NONE, |p| {
        let lock = p.lockfile()?;
        let (before, axum) = lock
            .split_once("name = \"axum\"")
            .ok_or("axum is not locked")?;
        let axum = axum.replacen("github.com/rust-lang", "example.com/mirror", 1);
        p.write("ws/Cargo.lock", &format!("{before}name = \"axum\"{axum}"))
    }),
];

const UNSUPPORTED_WORKSPACES: &[Case] = &[
    case("path to an axum without a library", NONE, |p| {
        p.write("ws/axum/Cargo.toml", &manifest("axum", ""))?;
        p.replace("ws/axum/Cargo.toml", "'0.1.0'", "'0.8.9'")?;
        p.write("ws/axum/src/main.rs", "fn main() {}\n")?;
        p.append("ws/zeta/Cargo.toml", &windows_axum("path = '../axum'"))?;
        p.lock()
    }),
    case("git repository of an axum without a library", NONE, |p| {
        p.write("repo/Cargo.toml", &manifest("axum", ""))?;
        p.replace("repo/Cargo.toml", "'0.1.0'", "'0.8.9'")?;
        p.write("repo/src/main.rs", "fn main() {}\n")?;
        let source = format!("git = '{}'", p.commit_repository()?);
        p.append("ws/zeta/Cargo.toml", &windows_axum(&source))?;
        p.lock_with_git()
    }),
    case(
        "path dependency outside the workspace",
        Some(&["zeta"]),
        |p| {
            p.write_crate("fork", "axum", "0.8.1")?;
            p.replace(
                "ws/zeta/Cargo.toml",
                "axum = '0.7'",
                "axum = { path = '../../fork' }",
            )?;
            p.replace("ws/alpha/Cargo.toml", "axum = '0.7'\n", "")?;
            p.lock()
        },
    ),
    case("one package under two names", None, |p| {
        p.append(
            "ws/alpha/Cargo.toml",
            "other = { package = 'tokio', version = '1' }\n",
        )
    }),
    case("manifest patch", NONE, |p| {
        p.write_crate("fork", "axum", "0.7.10")?;
        p.append(
            "ws/Cargo.toml",
            "[patch.crates-io]\naxum = { path = '../fork' }\n",
        )
    }),
    case("manifest replace", NONE, |p| {
        p.write_crate("fork", "axum", "0.7.9")?;
        p.append(
            "ws/Cargo.toml",
            "[replace]\n'axum:0.7.9' = { path = '../fork' }\n",
        )
    }),
    case("config patch", NONE, |p| {
        p.write_crate("fork", "axum", "0.7.10")?;
        p.write(
            "ws/.cargo/config.toml",
            "[patch.crates-io]\naxum = { path = '../fork' }\n",
        )
    }),
    case("config path override", NONE, |p| {
        p.write_crate("fork", "axum", "0.7.9")?;
        p.write("ws/.cargo/config.toml", "paths = ['../fork']\n")
    }),
    case("config lockfile path", NONE, |p| {
        p.write(
            "ws/.cargo/config.toml",
            "[resolver]\nlockfile-path = 'other/Cargo.lock'\n",
        )
    }),
    case("config include", NONE, |p| {
        p.write("ws/.cargo/extra.toml", "")?;
        p.write("ws/.cargo/config.toml", "include = ['extra.toml']\n")
    }),
];

fn assert_resolved_by_cargo(cases: &[Case]) -> TestResult {
    for case in cases {
        let name = case.name;
        let project = Project::new()?;
        (case.change)(&project)?;
        let lock = project.lock_bytes();

        let output = project.check(&["--offline"])?;
        let updated_lock = project.lock_bytes();
        project.restore_lock(lock.as_deref())?;
        match case.axum_08 {
            Some(expected) => {
                let resolved = project.resolved_axum_08_members(&["--offline"])?;
                assert_eq!(resolved, expected, "{name}");
                assert_eq!(axum_08_members(&output)?, resolved, "{name}");
            }
            None => assert_cargo_error(&project, &output, &["--offline"], name)?,
        }
        assert_eq!(project.lock_bytes(), updated_lock, "{name}");

        project.restore_lock(lock.as_deref())?;
        project.disconnect()?;
        let output = project.check(&["--offline"])?;
        assert_cargo_error(&project, &output, &["--offline"], name)?;
    }
    Ok(())
}

#[test]
fn cargo_resolves_stale_locks() -> TestResult {
    assert_resolved_by_cargo(STALE_LOCKS)
}

#[test]
fn cargo_resolves_what_the_lock_leaves_open() -> TestResult {
    assert_resolved_by_cargo(UNSUPPORTED_WORKSPACES)
}

#[test]
fn config_and_baseline_errors_come_before_resolution_errors() -> TestResult {
    let project = Project::new()?;
    fs::remove_file(project.path("ws/Cargo.lock"))?;
    project.disconnect()?;
    project.write("bad.toml", "version = 1\nunknown = true\n")?;
    for output in [
        project.check(&["--offline", "--config", "../bad.toml"])?,
        project.doctor(&["inspect", "deps", "--offline", "--config", "../bad.toml"])?,
    ] {
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        assert!(stderr(&output).contains("bad.toml"), "{}", stderr(&output));
    }

    let output = project.doctor(&["baseline", "--check", "--offline", "--output", "none.json"])?;
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("none.json"), "{}", stderr(&output));
    assert_eq!(project.lock_bytes(), None);
    Ok(())
}

#[test]
fn inspect_config_reads_the_workspace_root_without_resolving_dependencies() -> TestResult {
    let project = Project::new()?;
    fs::remove_file(project.path("ws/Cargo.lock"))?;
    project.write("ws/web-doctor.toml", "max_warnings = 17\n")?;
    let mut inspect = Command::cargo_bin("cargo-axum-doctor")?;
    inspect
        .current_dir(project.dir.path())
        .env("CARGO_HOME", project.path("home"))
        .env_remove("CARGO_RESOLVER_LOCKFILE_PATH")
        .args([
            "inspect",
            "config",
            "--offline",
            "--manifest-path",
            "ws/alpha/Cargo.toml",
        ]);
    let output = inspect.output()?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!project.path("ws/Cargo.lock").exists());
    let stdout = std::str::from_utf8(&output.stdout)?;
    let root = stdout
        .lines()
        .find_map(|line| line.strip_prefix("workspace_root: "))
        .ok_or("missing workspace root")?;
    assert_eq!(fs::canonicalize(root)?, project.path("ws").canonicalize()?);
    assert!(stdout.contains("max_warnings: 17\n"), "{stdout}");

    project.disconnect()?;
    let offline = inspect.output()?;
    assert!(offline.status.success(), "{}", stderr(&offline));
    assert_eq!(offline.stdout, output.stdout);
    assert!(!project.path("ws/Cargo.lock").exists());
    Ok(())
}

#[test]
fn inspect_config_validates_lock_and_package_before_loading_config() -> TestResult {
    let project = Project::new()?;
    project.write("ws/web-doctor.toml", "unknown = true\n")?;
    let missing = ["inspect", "config", "--offline", "--package", "missing"];
    let output = project.doctor(&missing)?;
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("package `missing` was not found"));

    fs::remove_file(project.path("ws/Cargo.lock"))?;
    let output = project.doctor(&["inspect", "config", "--offline", "--locked"])?;
    assert_cargo_error(
        &project,
        &output,
        &["--offline", "--locked"],
        "missing lock",
    )?;
    assert_eq!(project.lock_bytes(), None);

    project.disconnect()?;
    let output = project.doctor(&missing)?;
    assert_cargo_error(&project, &output, &["--offline"], "missing dependency")?;
    Ok(())
}

#[test]
fn locked_rejects_stale_locks_like_cargo() -> TestResult {
    for (name, from, to) in [
        ("requirement", "axum = '0.7'", "axum = '0.8'"),
        (
            "feature that only the registry can explain",
            "axum = '0.7'",
            "axum = { version = '0.7', features = ['macros'] }",
        ),
    ] {
        let project = Project::new()?;
        project.replace("ws/zeta/Cargo.toml", from, to)?;
        let flags = ["--locked", "--offline"];
        let output = project.check(&flags)?;
        assert!(stderr(&output).contains("--locked was passed"), "{name}");
        assert_cargo_error(&project, &output, &flags, name)?;
    }
    Ok(())
}

#[test]
fn locked_checks_ignore_binary_only_axum_like_cargo() -> TestResult {
    let project = Project::new()?;
    fs::rename(
        project.path("vendor/axum-0.8.9/src/lib.rs"),
        project.path("vendor/axum-0.8.9/src/main.rs"),
    )?;
    project.append("ws/zeta/Cargo.toml", &windows_axum("version = '0.8'"))?;
    project.lock()?;
    let flags = ["--locked", "--offline"];
    let resolved = project.resolved_axum_08_members(&flags)?;
    assert!(resolved.is_empty());
    assert_eq!(axum_08_members(&project.check(&flags)?)?, resolved);
    Ok(())
}

#[test]
fn stale_lock_takes_precedence_over_analysis_and_output() -> TestResult {
    let project = Project::new()?;
    project.require_unlocked_feature()?;
    let lock = project.lockfile()?;
    let flags = ["--locked", "--offline"];
    let output =
        project.check(&[&flags[..], &["--output", "report.json", "--benchmark"]].concat())?;
    assert_cargo_error(&project, &output, &flags, "valid source")?;
    assert!(output.stdout.is_empty());
    assert!(!project.path("ws/report.json").exists());

    fs::write(project.path("ws/zeta/src/lib.rs"), [0xff])?;
    let output = project.check(&flags)?;
    assert_cargo_error(&project, &output, &flags, "unreadable source")?;
    assert!(output.stdout.is_empty());
    assert_eq!(project.lockfile()?, lock);

    project.lock()?;
    let output = project.check(&flags)?;
    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    assert!(stderr(&output).contains("failed to read source file"));
    Ok(())
}

#[test]
fn locked_verifies_the_lock_without_crates() -> TestResult {
    let project = Project::new()?;
    project.write_crate("repo", "remote", "1.0.0")?;
    let repository = project.commit_repository()?;
    project.append(
        "ws/zeta/Cargo.toml",
        &format!("remote = {{ git = '{repository}' }}\n"),
    )?;
    project.lock_with_git()?;
    let lock = project.lockfile()?;
    let resolved = project.resolved_axum_08_members(&["--locked"])?;

    project.remove_crates()?;
    project.git(&["commit", "--quiet", "--allow-empty", "--message", "Next"])?;
    let output = project.check(&["--locked"])?;
    assert_eq!(axum_08_members(&output)?, resolved);
    let output = project.doctor(&["inspect", "deps", "--locked"])?;
    assert_cargo_error(&project, &output, &["--locked"], "dependency graph")?;

    project.require_unlocked_feature()?;
    let output = project.check(&["--locked"])?;
    assert!(stderr(&output).contains("--locked was passed"));
    assert_cargo_error(&project, &output, &["--locked"], "stale lock")?;
    assert_eq!(project.lockfile()?, lock);
    Ok(())
}

#[test]
fn environment_can_move_the_lock() -> TestResult {
    let project = Project::new()?;
    project.disconnect()?;
    assert!(project.check(&["--offline"])?.status.success());

    let output = Command::cargo_bin("cargo-axum-doctor")?
        .args(["check", "--offline"])
        .current_dir(project.path("ws"))
        .env("CARGO_HOME", project.path("home"))
        .env(
            "CARGO_RESOLVER_LOCKFILE_PATH",
            project.path("other/Cargo.lock"),
        )
        .output()?;
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    Ok(())
}

#[test]
fn git_dependencies_match_their_locked_reference() -> TestResult {
    let project = Project::new()?;
    project.write_crate("repo", "remote", "1.0.0")?;
    let repository = project.commit_repository()?;
    project.append(
        "ws/zeta/Cargo.toml",
        &format!("remote = {{ git = '{repository}', tag = 'v1' }}\n"),
    )?;
    project.lock_with_git()?;
    let resolved = project.resolved_axum_08_members(&["--offline"])?;

    project.disconnect()?;
    let output = project.check(&["--offline"])?;
    assert_eq!(axum_08_members(&output)?, resolved, "same tag");
    project.replace("ws/zeta/Cargo.toml", "'v1'", "'v2'")?;
    let output = project.check(&["--offline"])?;
    assert_cargo_error(&project, &output, &["--offline"], "different tag")
}

#[test]
fn features_do_not_update_the_lock_without_locked() -> TestResult {
    let project = Project::new()?;
    project.require_unlocked_feature()?;
    let lock = project.lockfile()?;
    let output = project.check(&["--offline"])?;
    assert_eq!(project.lockfile()?, lock);

    let resolved = project.resolved_axum_08_members(&["--offline"])?;
    assert_ne!(project.lockfile()?, lock);
    assert_eq!(axum_08_members(&output)?, resolved);
    Ok(())
}

#[test]
fn inspect_deps_does_not_read_rust_sources() -> TestResult {
    let project = Project::new()?;
    fs::write(project.path("ws/alpha/src/lib.rs"), [0xff])?;
    let modules = project.doctor(&["inspect", "modules", "--offline"])?;
    assert_eq!(modules.status.code(), Some(4), "{}", stderr(&modules));
    assert!(stderr(&modules).contains("failed to read source file"));

    let output = project.doctor(&["inspect", "deps", "--offline"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        String::from_utf8(output.stdout)?,
        format!("{:<20} 0.7.9\n{:<20} 1.52.0\n", "axum", "tokio")
    );
    Ok(())
}

#[test]
fn inspect_deps_checks_path_globs_after_package_selection() -> TestResult {
    let project = Project::new()?;
    project.write(
        "ws/doctor.toml",
        "version = 1\n[rules]\nAXD1001 = 'warn'\n[paths]\ninclude = ['{']\n",
    )?;
    let inspect = |package: &str| {
        project.doctor(&[
            "inspect",
            "deps",
            "--offline",
            "--config",
            "doctor.toml",
            "--package",
            package,
        ])
    };
    let missing = inspect("missing")?;
    assert_eq!(missing.status.code(), Some(2), "{}", stderr(&missing));
    assert!(stderr(&missing).contains("package `missing` was not found"));
    let output = inspect("alpha")?;
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("ignoring retired rule `AXD1001`"));
    assert!(stderr(&output).contains("invalid include path glob"));
    Ok(())
}

#[test]
fn dependency_outputs_ignore_packages_that_only_the_lock_lists() -> TestResult {
    let project = Project::new()?;
    assert!(project.lockfile()?.contains("version = \"0.2.25\""));

    let output = project.doctor(&["inspect", "deps", "--offline"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        String::from_utf8(output.stdout)?,
        format!("{:<20} 0.7.9\n{:<20} 1.52.0\n", "axum", "tokio")
    );

    project.replace(
        "ws/alpha/Cargo.toml",
        "[dependencies]",
        "[features]\ndefault = ['tokio-old']\n[dependencies]",
    )?;
    let output = project.doctor(&["inspect", "deps", "--offline"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        String::from_utf8(output.stdout)?,
        format!("{:<20} 0.7.9\n{:<20} 0.2.25, 1.52.0\n", "axum", "tokio")
    );

    project.disconnect()?;
    let output = project.doctor(&["inspect", "deps", "--offline"])?;
    assert_cargo_error(&project, &output, &["--offline"], "dependency graph")
}

#[test]
#[cfg(feature = "unstable-api")]
fn public_snapshot_keeps_the_dependency_graph() -> TestResult {
    use axum_doctor::{unstable::build_project_snapshot, ScanOptions};

    let project = Project::new()?;
    project.write_crate("ws/axum", "axum", "0.8.1")?;
    project.write("ws/axum/Cargo.toml", &manifest("axum", ""))?;
    project.replace("ws/Cargo.toml", "'zeta', 'alpha'", "'zeta', 'axum'")?;
    project.write(
        "ws/zeta/Cargo.toml",
        &manifest("zeta", "axum = { path = '../axum' }"),
    )?;
    project.lock()?;
    let (snapshot, _) = build_project_snapshot(&ScanOptions {
        manifest_path: Some(project.path("ws/Cargo.toml").try_into()?),
        offline: true,
        ..ScanOptions::default()
    })?;
    let names = snapshot.dependencies.versions.keys().collect::<Vec<_>>();
    assert_eq!(names, ["axum", "zeta"]);
    Ok(())
}
