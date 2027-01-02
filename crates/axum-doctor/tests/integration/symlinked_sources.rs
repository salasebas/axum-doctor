use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

use assert_cmd::cargo::CommandCargoExt;
use axum_doctor::{run_check, FileOverlay, ScanOptions};
use camino::Utf8PathBuf;
use tempfile::TempDir;

use crate::support::lockfile::lock_dependencies;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const DBG: &str = "pub fn f() { dbg!(1); }";
const HANDLER: &str = "pub async fn h() -> String { x().await.unwrap() }";
const ROUTER: &str = "use axum::{Router, routing::get};\npub fn app() -> Router { Router::new()";

struct Project {
    root: Utf8PathBuf,
    options: ScanOptions,
    _dir: TempDir,
}

impl Project {
    fn new(files: &[(&str, &str)], links: &[(&str, &str)]) -> TestResult<Self> {
        let dir = tempfile::tempdir()?;
        let root = Utf8PathBuf::try_from(dir.path().canonicalize()?)?;
        let options = ScanOptions {
            manifest_path: Some(root.join("Cargo.toml")),
            package: Some("app".into()),
            offline: true,
            ..ScanOptions::default()
        };
        let project = Self {
            root,
            options,
            _dir: dir,
        };
        project.write(
            "Cargo.toml",
            "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
             [workspace]\n\
             [dependencies]\naxum = '0.8'\n",
        )?;
        project.write(
            "axum-doctor.toml",
            "[rules]\nAXD3009.enabled = true\nAXD8002.enabled = true\n",
        )?;
        for (path, text) in files {
            project.write(path, text)?;
        }
        for (path, target) in links {
            project.link(path, target)?;
        }
        lock_dependencies(project.root.as_std_path())?;
        Ok(project)
    }

    fn write(&self, path: &str, text: &str) -> TestResult {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().ok_or("path has no parent")?)?;
        Ok(fs::write(path, text)?)
    }

    fn link(&self, path: &str, target: &str) -> TestResult {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().ok_or("path has no parent")?)?;
        Ok(symlink(target, path)?)
    }

    fn findings(&self) -> TestResult<Vec<String>> {
        let report = run_check(&self.options)?;
        Ok(report
            .diagnostics
            .iter()
            .filter_map(|diagnostic| {
                let span = diagnostic.span.as_ref()?;
                Some(format!("{} {}:{}", diagnostic.id, span.file, span.line))
            })
            .collect())
    }

    fn fingerprints(&self) -> TestResult<Vec<String>> {
        let report = run_check(&self.options)?;
        Ok(report
            .diagnostics
            .into_iter()
            .filter(|diagnostic| diagnostic.span.is_some())
            .map(|diagnostic| diagnostic.fingerprint)
            .collect())
    }
}

#[test]
fn a_file_and_its_symlink_give_one_set_of_findings_and_suppressions() -> TestResult {
    let project = Project::new(
        &[
            ("src/lib.rs", "mod admin; mod alias;"),
            (
                "src/admin.rs",
                "pub fn f() { dbg!(1); }\n\
                 // axum-doctor: ignore AXD4004 reason=\"kept\"\n\
                 pub fn g() { dbg!(2); }\n\
                 // axum-doctor: ignore AXD8002 reason=\"stale\"\n\
                 pub fn unused() {}\n",
            ),
        ],
        &[("src/alias.rs", "admin.rs")],
    )?;
    assert_eq!(
        project.findings()?,
        ["AXD4004 src/admin.rs:1", "AXD0007 src/admin.rs:4"]
    );
    assert_eq!(run_check(&project.options)?.summary.suppressed, 1);
    Ok(())
}

#[test]
fn an_unscanned_real_file_is_reported_once_and_new_links_keep_its_fingerprint() -> TestResult {
    let project = Project::new(
        &[
            ("src/lib.rs", "mod alias; mod b; mod a;"),
            ("shared/admin.rs", DBG),
        ],
        &[
            ("src/b.rs", "../shared/admin.rs"),
            ("src/alias.rs", "../shared/admin.rs"),
        ],
    )?;
    assert_eq!(project.findings()?, ["AXD4004 shared/admin.rs:1"]);
    let before = project.fingerprints()?;
    project.link("src/a.rs", "../shared/admin.rs")?;
    assert_eq!(project.fingerprints()?, before);
    Ok(())
}

#[test]
fn an_excluded_real_file_is_still_scanned_through_its_symlink() -> TestResult {
    let project = Project::new(
        &[
            ("src/lib.rs", "mod admin; mod alias;"),
            ("src/admin.rs", DBG),
            ("web-doctor.toml", "[paths]\nexclude = ['src/admin.rs']"),
        ],
        &[("src/alias.rs", "admin.rs")],
    )?;
    assert_eq!(project.findings()?, ["AXD4004 src/admin.rs:1"]);
    Ok(())
}

#[test]
fn handlers_resolve_through_the_symlink() -> TestResult {
    let handler = "AXD8002 src/admin.rs:1";
    let kid = "AXD8002 src/alias/kid.rs:1";
    for (modules, path, admin, expected) in [
        ("mod admin; mod alias;", "alias::h", HANDLER, handler),
        ("mod alias;", "alias::h", HANDLER, handler),
        ("mod alias;", "alias::kid::h", "pub mod kid;", kid),
    ] {
        let lib = format!("{modules}\n{ROUTER}.route(\"/a\", get({path})) }}");
        let project = Project::new(
            &[
                ("src/lib.rs", &lib),
                ("src/admin.rs", admin),
                ("src/alias/kid.rs", HANDLER),
            ],
            &[("src/alias.rs", "admin.rs")],
        )?;
        let findings = project.findings()?;
        let unwraps = findings
            .iter()
            .filter(|finding| finding.starts_with("AXD8002"))
            .collect::<Vec<_>>();
        assert_eq!(unwraps, [expected], "{modules} {path}");
    }
    Ok(())
}

#[test]
fn a_symlink_does_not_change_which_glob_a_cycle_reads_first() -> TestResult {
    let lib = format!(
        "pub mod x {{ pub use crate::a::*; }}
        pub mod a {{ pub use crate::b::*; pub use crate::d::*; }}
        pub mod b {{ pub fn from_lib() {{}} }}
        pub mod d {{ {HANDLER} }}
        {ROUTER}.route(\"/\", get(x::h)) }}"
    );
    let main = "pub mod x { pub use crate::b::*; }
        pub mod b { pub use crate::a::*; pub use crate::e::*; }
        pub mod a { pub fn from_bin() {} }
        pub mod e { pub async fn h() {} }
        fn main() {}";
    let project = Project::new(
        &[("src/z.in", &lib), ("src/main.rs", main)],
        &[("src/lib.rs", "z.in")],
    )?;
    let findings = project.findings()?;
    let handler = "AXD8002 src/z.in:4".to_owned();
    assert!(findings.contains(&handler), "{findings:?}");
    Ok(())
}

#[test]
fn a_symlinked_module_prefers_its_own_names_over_a_glob() -> TestResult {
    let own_function = format!("use crate::other::*;\n{HANDLER}");
    let own_module = format!("use crate::other::*;\npub mod inner {{ pub mod local {{ {HANDLER} }} pub use self::local::*; }}");
    for (items, path) in [(own_function, "h"), (own_module, "inner::h")] {
        let project = Project::new(
            &[
                ("src/lib.rs", "mod alias; mod other;"),
                (
                    "src/other.rs",
                    "pub async fn h() {}\npub mod inner { pub async fn h() {} }",
                ),
                (
                    "shared/admin.rs",
                    &format!("{items}\n{ROUTER}.route(\"/a\", get({path})) }}"),
                ),
            ],
            &[("src/alias.rs", "../shared/admin.rs")],
        )?;
        let findings = project.findings()?;
        let handler = "AXD8002 shared/admin.rs:2".to_owned();
        assert!(findings.contains(&handler), "{path} {findings:?}");
    }
    Ok(())
}

#[test]
fn a_file_is_test_only_when_only_tests_reach_it_by_any_path() -> TestResult {
    let admin = "AXD4004 src/admin.rs:1";
    let kid = "AXD4004 src/alias/kid.rs:1";
    let cases: [(&str, &[&str]); 4] = [
        ("#[cfg(test)] mod alias;", &[]),
        ("#[cfg(test)] mod admin; mod alias;", &[admin, kid]),
        ("mod admin; #[cfg(test)] mod alias;", &[admin]),
        ("#[cfg(test)] mod admin; #[cfg(test)] mod alias;", &[]),
    ];
    for (lib, expected) in cases {
        let project = Project::new(
            &[
                ("src/lib.rs", lib),
                ("src/admin.rs", &format!("{DBG} mod kid;")),
                ("src/alias/kid.rs", DBG),
            ],
            &[("src/alias.rs", "admin.rs")],
        )?;
        assert_eq!(project.findings()?, expected, "{lib}");
    }
    Ok(())
}

#[test]
fn local_and_explicit_modules_start_in_the_source_directory() -> TestResult {
    let project = Project::new(
        &[
            ("src/lib.rs", "mod foo;"),
            (
                "src/foo.rs",
                r#"
                #[test] fn check() { mod local { #[path = "x.rs"] mod x; } }
                #[cfg(test)] #[path = "custom"] mod named { mod y; }
                mod live { #[path = "x.rs"] mod x; }
                #[cfg(test)] mod after;
            "#,
            ),
            ("src/local/x.rs", DBG),
            ("src/custom/y.rs", DBG),
            ("src/foo/live/x.rs", DBG),
            ("src/foo/after.rs", DBG),
        ],
        &[],
    )?;
    assert_eq!(project.findings()?, ["AXD4004 src/foo/live/x.rs:1"]);
    Ok(())
}

#[test]
fn path_attributes_start_from_the_directory_of_the_symlink() -> TestResult {
    let reported = ["AXD4004 shared/admin.rs:1", "AXD4004 src/nested/kid.rs:1"];
    for (attribute, expected) in [("", &reported[..]), ("#[cfg(test)]", &[])] {
        let project = Project::new(
            &[
                (
                    "src/lib.rs",
                    &format!("{attribute} #[path = \"nested/alias.rs\"] mod alias;"),
                ),
                (
                    "shared/admin.rs",
                    &format!("{DBG} #[path = \"kid.rs\"] mod kid;"),
                ),
                ("src/nested/kid.rs", DBG),
            ],
            &[("src/nested/alias.rs", "../../shared/admin.rs")],
        )?;
        assert_eq!(project.findings()?, expected, "{attribute}");
    }
    Ok(())
}

fn shared_by_two_modules(shared: &str, a: &str, b: &str) -> TestResult<Project> {
    Project::new(
        &[
            ("src/lib.rs", "pub mod a; pub mod b;"),
            (
                "src/main.rs",
                "fn main() { axum::serve(l, app::a::x::app()); axum::serve(l, app::b::x::app()); }",
            ),
            ("src/a/mod.rs", &format!("pub mod x;\n{a}")),
            ("src/b/mod.rs", &format!("pub mod x;\n{b}")),
            ("shared/x.rs", shared),
        ],
        &[
            ("src/a/x.rs", "../../shared/x.rs"),
            ("src/b/x.rs", "../../shared/x.rs"),
        ],
    )
}

#[test]
fn super_keeps_the_meaning_it_has_in_each_module() -> TestResult {
    let project = shared_by_two_modules(
        &format!("{ROUTER}.route(\"/a\", get(super::h)) }}"),
        HANDLER,
        HANDLER,
    )?;
    assert_eq!(
        project.findings()?,
        ["AXD8002 src/a/mod.rs:2", "AXD8002 src/b/mod.rs:2"]
    );

    let layered = format!(
        "{ROUTER}.route(\"/a\", axum::routing::post(h)).layer(super::layer()) }}
        async fn h(mut form: axum::extract::Multipart) {{
            form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?;
        }}"
    );
    let unlimited = "pub fn layer() -> Limit { axum::extract::DefaultBodyLimit::disable() }";
    let trace = "pub fn layer() -> TraceLayer { TraceLayer::new_for_http() }";
    let limited = ["AXD3009 shared/x.rs:4"];
    for (a, b, expected) in [
        (unlimited, unlimited, &[][..]),
        (unlimited, trace, &limited),
        (trace, unlimited, &limited),
    ] {
        let findings = shared_by_two_modules(&layered, a, b)?.findings()?;
        assert_eq!(findings, expected, "{a} {b}");
    }
    Ok(())
}

#[cfg(feature = "unstable-api")]
#[test]
fn auth_markers_stay_with_the_handler_of_each_module() -> TestResult {
    let post = format!("{ROUTER}.route(\"/a\", axum::routing::post(super::h)) }}");
    let guarded = "pub async fn h(user: CurrentUser) {}";
    let open = "pub async fn h() {}";
    let unresolved = "mod other { pub async fn h() {} }\npub use self::other::*;";
    for (a, b, has_unmarked) in [
        (guarded, guarded, false),
        (guarded, open, true),
        (open, guarded, true),
        (guarded, unresolved, true),
    ] {
        let project = shared_by_two_modules(&post, a, b)?;
        crate::support::stubs::stub_dependencies(project.root.as_std_path())?;
        project.write("axum-doctor.toml", "[rules]\nAXD9001 = 'warn'")?;
        let (snapshot, _) = axum_doctor::unstable::build_project_snapshot(&project.options)?;
        let unmarked = snapshot
            .route_index
            .routes
            .iter()
            .any(|route| route.auth_markers.is_empty());
        assert_eq!(unmarked, has_unmarked, "{a} {b}");
    }
    Ok(())
}

#[test]
fn a_timeout_covers_the_router_of_the_module_that_applies_it() -> TestResult {
    for (modules, routers) in [
        ("mod admin; #[cfg(test)] mod alias;", &["admin"][..]),
        ("mod admin; mod alias;", &["admin", "alias"]),
    ] {
        let mut lib = modules.to_owned();
        let mut main = "fn main() {".to_owned();
        for module in routers {
            lib.push_str(&format!(
                "\npub fn {module}_app() -> axum::Router {{ {module}::app().layer(tower_http::timeout::TimeoutLayer::new(D)) }}"
            ));
            main.push_str(&format!(" axum::serve(l, app::{module}_app());"));
        }
        main.push('}');
        let project = Project::new(
            &[
                ("src/lib.rs", &lib),
                ("src/main.rs", &main),
                (
                    "src/admin.rs",
                    &format!("{ROUTER}.route(\"/a\", get(h)) }}\nasync fn h() {{ load().await }}"),
                ),
            ],
            &[("src/alias.rs", "admin.rs")],
        )?;
        assert!(project.findings()?.is_empty(), "{modules}");
    }
    Ok(())
}

#[test]
fn an_overlay_for_any_path_replaces_the_one_file() -> TestResult {
    let mut project = Project::new(
        &[
            ("src/lib.rs", "mod admin; mod alias;"),
            ("src/admin.rs", ""),
        ],
        &[("src/alias.rs", "admin.rs"), ("src/linked", ".")],
    )?;
    assert!(project.findings()?.is_empty());
    for path in ["src/admin.rs", "src/alias.rs", "src/linked/admin.rs"] {
        project.options.overlays = vec![FileOverlay::new(path, DBG, "1")];
        assert_eq!(project.findings()?, ["AXD4004 src/admin.rs:1"], "{path}");
    }

    project.options.overlays = vec![FileOverlay::new("src/linked/new.rs", DBG, "1")];
    assert_eq!(project.findings()?, ["AXD4004 src/new.rs:1"]);

    let mut linked = Project::new(
        &[
            (
                "src/lib.rs",
                &format!("mod real; mod linked;\n{ROUTER}.route(\"/a\", get(linked::h)) }}"),
            ),
            ("src/real/mod.rs", ""),
        ],
        &[("src/linked", "real")],
    )?;
    linked.options.overlays = vec![FileOverlay::new("src/linked/mod.rs", HANDLER, "1")];
    let findings = linked.findings()?;
    assert!(
        findings.contains(&"AXD8002 src/real/mod.rs:1".into()),
        "{findings:?}"
    );

    let real = Project::new(
        &[("src/lib.rs", "mod alias;"), ("shared/admin.rs", "")],
        &[("src/alias.rs", "../shared/admin.rs")],
    )?;
    let options = ScanOptions {
        overlays: vec![FileOverlay::new("shared/admin.rs", DBG, "1")],
        ..real.options.clone()
    };
    assert_eq!(run_check(&options)?.summary.warn, 1);
    Ok(())
}

#[test]
fn a_symlink_adds_no_duplicate_route_and_hides_none() -> TestResult {
    let handler = "async fn h() {}";
    let sub = "pub fn sub() -> Router { Router::new().route(\"/a\", get(h)) }";
    for (nested, expected) in [
        ("crate::admin::sub()", &["AXD2003 src/admin.rs:2"][..]),
        ("crate::alias::sub()", &["AXD2003 src/admin.rs:2"]),
        ("crate::other::sub()", &[]),
    ] {
        let admin = format!(
            "{ROUTER}.route(\"/v1/a\", get(h)).nest(\"/v1\", {nested}) }}\n{sub}\n{handler}"
        );
        let project = Project::new(
            &[
                ("src/lib.rs", "mod admin; mod alias;"),
                ("src/admin.rs", &admin),
            ],
            &[("src/alias.rs", "admin.rs")],
        )?;
        let findings = project.findings()?;
        let duplicates = findings
            .iter()
            .filter(|finding| finding.starts_with("AXD2003"))
            .collect::<Vec<_>>();
        assert_eq!(duplicates, expected, "{nested}");
    }
    Ok(())
}

#[test]
fn a_symlinked_file_that_does_not_parse_is_listed_once() -> TestResult {
    let project = Project::new(
        &[
            ("src/lib.rs", "mod real; mod alias;"),
            ("src/real.rs", "fn broken( {"),
        ],
        &[("src/alias.rs", "real.rs")],
    )?;
    assert_eq!(project.findings()?, ["AXD0008 src/real.rs:1"]);
    let output = Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(&project.root)
        .args(["baseline", "--write", "-p", "app", "--offline"])
        .output()?;
    let stderr = String::from_utf8(output.stderr)?;
    assert_eq!(stderr.matches(".rs:1:").count(), 1, "{stderr}");
    assert!(stderr.contains("src/real.rs:1:"), "{stderr}");
    Ok(())
}

#[test]
fn the_summary_counts_a_symlinked_file_once() -> TestResult {
    let project = Project::new(
        &[
            ("src/lib.rs", "mod admin; mod alias;"),
            ("src/admin.rs", ""),
        ],
        &[("src/alias.rs", "admin.rs")],
    )?;
    let output = Command::cargo_bin("cargo-axum-doctor")?
        .current_dir(&project.root)
        .args([
            "check",
            "-p",
            "app",
            "--offline",
            "--verbose",
            "--fail-on",
            "off",
        ])
        .output()?;
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("source files scanned: 2"), "{stdout}");
    Ok(())
}
