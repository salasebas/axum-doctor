//! Temporary benchmark: splits the cost of a tiny scan by cause. Delete it with its workflow.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use std::ffi::{OsStr, OsString};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use axum_doctor::{run_check, EditorWorkspace, ScanOptions};

type Run = Box<dyn Fn() + Sync>;
type FileOperation = (&'static str, fn(&Path));

const LOCK: &str = r#"version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = ["axum"]

[[package]]
name = "axum"
version = "0.8.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0000000000000000000000000000000000000000000000000000000000000000"
"#;

const MAIN: &str = r#"use axum::{routing::get, Router};
async fn list() -> String { std::env::var("X").unwrap() }
#[tokio::main]
async fn main() { let app: Router = Router::new().route("/users", get(list)); dbg!(1); }
"#;

fn main() {
    if env::args().nth(1).as_deref() == Some("noop") {
        return;
    }
    let loops = env::var("BENCH_N").map_or(200, |n| n.parse().unwrap());
    let real_cargo = var("REAL_CARGO");
    let trivial = var("TRIVIAL");
    let trivial_static = var("TRIVIAL_STATIC");
    let target = PathBuf::from(var("BENCH_TARGET"));
    let me = env::current_exe().unwrap();
    let cli = me
        .ancestors()
        .nth(2)
        .unwrap()
        .join(format!("cargo-axum-doctor{}", env::consts::EXE_SUFFIX));

    let work = tempfile::tempdir().unwrap();
    let app = work.path().join("app");
    let bare = work.path().join("bare");
    write_project(&app, "[dependencies]\naxum = '0.8'\n", MAIN);
    fs::write(app.join("Cargo.lock"), LOCK).unwrap();
    write_project(&bare, "", "fn main() {}\n");

    // The same environment as `tests/integration/support/cargo_env.rs`.
    env::set_var("CARGO_HOME", target.join("cargo-home/windows-root-cause"));
    env::set_var("CARGO_TARGET_DIR", &target);
    env::set_var("CARGO_NET_OFFLINE", "true");
    env::set_var("CARGO", &real_cargo);

    let app_manifest = app.join("Cargo.toml");
    let metadata = |flag: &str, manifest: &Path| {
        let mut args = ["metadata", "--format-version=1", flag, "--manifest-path"]
            .map(OsString::from)
            .to_vec();
        args.push(manifest.into());
        args
    };
    let no_deps = metadata("--no-deps", &app_manifest);
    let resolved = metadata("--offline", &bare.join("Cargo.toml"));
    let version = ["--version".into()];
    let options = ScanOptions {
        manifest_path: Some(app_manifest.clone().try_into().unwrap()),
        ..ScanOptions::default()
    };
    let editor = EditorWorkspace::load(&options).unwrap();
    let shell_no_op = if cfg!(windows) {
        piped("cmd", &["/c".into(), "exit".into()])
    } else {
        piped("true", &[])
    };

    let cases: Vec<(&str, Run)> = vec![
        ("exe: trivial, piped", piped(&trivial, &[])),
        ("exe: trivial, null stdio", nulled(&trivial)),
        ("exe: trivial, static CRT", piped(&trivial_static, &[])),
        ("exe: large debug exe", piped(&me, &["noop".into()])),
        ("exe: shell no-op", shell_no_op),
        ("cargo --version, toolchain", piped(&real_cargo, &version)),
        ("cargo --version, rustup proxy", piped("cargo", &version)),
        (
            "metadata --no-deps, toolchain",
            piped(&real_cargo, &no_deps),
        ),
        ("metadata --no-deps, rustup proxy", piped("cargo", &no_deps)),
        (
            "metadata, resolved, toolchain",
            piped(&real_cargo, &resolved),
        ),
        (
            "metadata, resolved, no rustc cache",
            cold_target(&real_cargo, &resolved),
        ),
        ("git --version", piped("git", &version)),
        ("git init, add, commit", git_commit(&[])),
        (
            "git init, add, commit, no maintenance",
            git_commit(&["-c", "maintenance.auto=false", "-c", "gc.auto=0"]),
        ),
        ("CLI --version", piped(&cli, &version)),
        (
            "CLI scan, one Cargo",
            piped(&cli, &["--manifest-path".into(), app_manifest.into()]),
        ),
        (
            "scan in process, no Cargo",
            Box::new(move || {
                assert!(!editor.check(Vec::new()).unwrap().diagnostics.is_empty());
            }),
        ),
        (
            "scan in process, one Cargo",
            Box::new(move || {
                assert!(!run_check(&options).unwrap().diagnostics.is_empty());
            }),
        ),
        (
            "thread with a 16 MiB stack",
            Box::new(|| {
                let thread = thread::Builder::new().stack_size(16 << 20);
                thread.spawn(|| black_box(1)).unwrap().join().unwrap();
            }),
        ),
        (
            "CPU loop",
            Box::new(|| {
                let mut state = black_box(1_u64);
                for step in 0..1_000_000_u64 {
                    state = black_box(state.rotate_left(5) ^ step);
                }
            }),
        ),
    ];
    let cases = cases
        .into_iter()
        .chain(console_cases(&trivial, &real_cargo, &no_deps))
        .collect::<Vec<_>>();

    for (_, run) in &cases {
        run();
    }
    println!("section\tcase\tp50 ms\tp90 ms\tper op ms");
    let mut alone = vec![Vec::with_capacity(loops); cases.len()];
    for _ in 0..loops {
        for ((_, run), times) in cases.iter().zip(&mut alone) {
            let start = Instant::now();
            run();
            times.push(start.elapsed());
        }
    }
    for ((name, _), times) in cases.iter().zip(alone) {
        let total = times.iter().sum();
        print_row("1 at a time", name, times, total);
    }
    for (name, run) in &cases {
        let (times, total) = four_at_a_time(loops / 2, run);
        print_row("4 at a time", name, times, total);
    }
    fresh_projects(loops, &real_cargo);
    for root in env::split_paths(&var("BENCH_DIRS")) {
        file_loops(&root);
    }
}

fn var(name: &str) -> OsString {
    env::var_os(name).unwrap_or_else(|| panic!("set {name}"))
}

fn write_project(root: &Path, dependencies: &str, main: &str) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n{dependencies}"),
    )
    .unwrap();
    fs::write(root.join("src/main.rs"), main).unwrap();
}

fn command(program: &OsStr, args: &[OsString]) -> Command {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    command
}

fn expect_success(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn piped(program: impl AsRef<OsStr>, args: &[OsString]) -> Run {
    let (program, args) = (program.as_ref().to_owned(), args.to_vec());
    Box::new(move || expect_success(&mut command(&program, &args)))
}

fn nulled(program: &OsStr) -> Run {
    let program = program.to_owned();
    Box::new(move || {
        let mut command = command(&program, &[]);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        assert!(command.status().unwrap().success());
    })
}

/// Makes Cargo ask `rustc` for its version and target again.
fn cold_target(cargo: &OsStr, args: &[OsString]) -> Run {
    let (cargo, args) = (cargo.to_owned(), args.to_vec());
    Box::new(move || {
        let target = tempfile::tempdir().unwrap();
        expect_success(command(&cargo, &args).env("CARGO_TARGET_DIR", target.path()));
    })
}

fn git_commit(options: &'static [&str]) -> Run {
    Box::new(move || {
        let repository = tempfile::tempdir().unwrap();
        fs::write(repository.path().join("main.rs"), MAIN).unwrap();
        for args in [
            &["init", "--quiet"][..],
            &["add", "."],
            &["commit", "--quiet", "--message", "Initial"],
        ] {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(options)
                .args(args)
                .current_dir(repository.path());
            expect_success(&mut git);
        }
    })
}

/// Times the phases of a typical test, which scans a project of its own.
fn fresh_projects(loops: usize, cargo: &OsStr) {
    const PHASES: [&str; 4] = ["create", "metadata --no-deps", "scan, one Cargo", "delete"];

    let next = AtomicUsize::new(0);
    let phases = thread::scope(|scope| {
        let workers = [(); 4].map(|()| {
            scope.spawn(|| {
                let mut runs = Vec::new();
                while next.fetch_add(1, Ordering::Relaxed) < loops {
                    let start = Instant::now();
                    let project = tempfile::tempdir().unwrap();
                    write_project(project.path(), "[dependencies]\naxum = '0.8'\n", MAIN);
                    fs::write(project.path().join("Cargo.lock"), LOCK).unwrap();
                    let created = Instant::now();
                    let manifest = project.path().join("Cargo.toml");
                    let args = [
                        "metadata",
                        "--format-version=1",
                        "--no-deps",
                        "--manifest-path",
                    ];
                    expect_success(Command::new(cargo).args(args).arg(&manifest));
                    let read = Instant::now();
                    let options = ScanOptions {
                        manifest_path: Some(manifest.try_into().unwrap()),
                        ..ScanOptions::default()
                    };
                    assert!(!run_check(&options).unwrap().diagnostics.is_empty());
                    let scanned = Instant::now();
                    project.close().unwrap();
                    runs.push([
                        created - start,
                        read - created,
                        scanned - read,
                        scanned.elapsed(),
                    ]);
                }
                runs
            })
        });
        workers.map(|worker| worker.join().unwrap()).concat()
    });
    for (index, phase) in PHASES.into_iter().enumerate() {
        let times = phases.iter().map(|run| run[index]).collect::<Vec<_>>();
        let total = times.iter().sum();
        print_row("4 fresh projects", phase, times, total);
    }
}

/// Starts children without the console of the parent, and with a hidden console of their own.
#[cfg(windows)]
fn console_cases(trivial: &OsStr, cargo: &OsStr, no_deps: &[OsString]) -> Vec<(&'static str, Run)> {
    use std::os::windows::process::CommandExt;

    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let flagged = |program: &OsStr, args: &[OsString], flags| -> Run {
        let (program, args) = (program.to_owned(), args.to_vec());
        Box::new(move || expect_success(command(&program, &args).creation_flags(flags)))
    };
    vec![
        (
            "exe: trivial, DETACHED_PROCESS",
            flagged(trivial, &[], DETACHED_PROCESS),
        ),
        (
            "exe: trivial, CREATE_NO_WINDOW",
            flagged(trivial, &[], CREATE_NO_WINDOW),
        ),
        (
            "metadata --no-deps, DETACHED_PROCESS",
            flagged(cargo, no_deps, DETACHED_PROCESS),
        ),
        (
            "metadata --no-deps, CREATE_NO_WINDOW",
            flagged(cargo, no_deps, CREATE_NO_WINDOW),
        ),
    ]
}

#[cfg(not(windows))]
fn console_cases(_: &OsStr, _: &OsStr, _: &[OsString]) -> Vec<(&'static str, Run)> {
    Vec::new()
}

fn four_at_a_time(loops: usize, run: &Run) -> (Vec<Duration>, Duration) {
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let times = thread::scope(|scope| {
        let workers = [(); 4].map(|()| {
            scope.spawn(|| {
                let mut times = Vec::new();
                while next.fetch_add(1, Ordering::Relaxed) < loops {
                    let start = Instant::now();
                    run();
                    times.push(start.elapsed());
                }
                times
            })
        });
        workers.map(|worker| worker.join().unwrap()).concat()
    });
    (times, start.elapsed())
}

fn print_row(section: &str, name: &str, mut times: Vec<Duration>, total: Duration) {
    times.sort_unstable();
    let ms = |time: Duration| time.as_secs_f64() * 1e3;
    println!(
        "{section}\t{name}\t{:.3}\t{:.3}\t{:.3}",
        ms(times[times.len() / 2]),
        ms(times[times.len() * 9 / 10]),
        ms(total) / times.len() as f64,
    );
}

fn file_loops(root: &Path) {
    const FILES: usize = 1000;

    fs::create_dir_all(root).unwrap();
    let dir = tempfile::tempdir_in(root).unwrap();
    let paths = (0..FILES)
        .map(|n| dir.path().join(format!("file{n}.rs")))
        .collect::<Vec<_>>();
    let section = format!("files in {}", root.display());
    let operations: [FileOperation; 7] = [
        ("create and write", |path| fs::write(path, MAIN).unwrap()),
        ("stat", |path| {
            black_box(fs::metadata(path).unwrap());
        }),
        ("stat, missing", |path| {
            assert!(!path.with_extension("none").exists());
        }),
        ("canonicalize", |path| {
            black_box(fs::canonicalize(path).unwrap());
        }),
        ("read", |path| {
            black_box(fs::read(path).unwrap());
        }),
        ("delete", |path| fs::remove_file(path).unwrap()),
        ("create and delete directory", |path| {
            fs::create_dir(path).unwrap();
            fs::remove_dir(path).unwrap();
        }),
    ];
    for (name, operation) in operations {
        let mut times = Vec::with_capacity(FILES);
        for path in &paths {
            let start = Instant::now();
            operation(path);
            times.push(start.elapsed());
        }
        let total = times.iter().sum();
        print_row(&section, name, times, total);
    }
}

#[test]
fn print_test_environment() {
    for name in [
        "CARGO",
        "RUSTUP_TOOLCHAIN",
        "CARGO_HOME",
        "TEMP",
        "TMPDIR",
        "PATH",
    ] {
        let value = env::var(name).unwrap_or_default();
        println!(
            "test env {name}={}",
            value.chars().take(600).collect::<String>()
        );
    }
}
