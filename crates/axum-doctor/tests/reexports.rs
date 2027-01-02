#![cfg(feature = "unstable-api")]

#[path = "reexports/block_scopes.rs"]
mod block_scopes;
#[path = "reexports/private_imports.rs"]
mod private_imports;
#[path = "support/stubs.rs"]
mod stubs;
mod support;

use std::fs;

use axum_doctor::unstable::build_project_snapshot;
use axum_doctor::{run_check, Confidence, Profile, ScanOptions};
use camino::Utf8PathBuf;
use stubs::stub_dependencies;

const HANDLERS: &str = "
pub mod users {
    pub async fn list() {}
    async fn hidden() {}
    pub mod nested { pub async fn show() {} }
}
pub mod admins {
    pub async fn list() {}
    pub async fn hidden() {}
}
";

type Case = (&'static str, &'static str, Option<&'static str>);
type Handler = (String, Option<String>);

fn project(
    files: &[(&str, &str)],
) -> Result<(tempfile::TempDir, ScanOptions), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"service\"\nversion = \"0.1.0\"\n[dependencies]\naxum = \"0.8\"\n",
    )?;
    for (path, source) in files {
        let path = temp.path().join(path);
        fs::create_dir_all(path.parent().ok_or("missing parent directory")?)?;
        fs::write(path, source)?;
    }
    stub_dependencies(temp.path())?;
    support::enable_rules(temp.path(), &["AXD7002"])?;
    let manifest = Utf8PathBuf::from_path_buf(temp.path().join("Cargo.toml"))
        .map_err(|path| format!("path is not UTF-8: {}", path.display()))?;
    Ok((
        temp,
        ScanOptions {
            manifest_path: Some(manifest),
            ..ScanOptions::default()
        },
    ))
}

fn resolved_handlers(files: &[(&str, &str)]) -> Result<Vec<Handler>, Box<dyn std::error::Error>> {
    let (_temp, options) = project(files)?;
    let (snapshot, _) = build_project_snapshot(&options)?;
    let mut handlers = snapshot
        .route_index
        .routes
        .into_iter()
        .map(|route| {
            let handler = route
                .handler_qualified_path
                .filter(|_| route.confidence != Confidence::Low);
            (route.span.file.to_string(), handler)
        })
        .collect::<Vec<_>>();
    handlers.sort();
    Ok(handlers)
}

#[test]
fn only_the_reexported_handler_contributes_body_findings() -> Result<(), Box<dyn std::error::Error>>
{
    let source = r#"
mod api { pub(crate) use super::users::*; }
mod other { pub async fn list() { panic!() } } mod users { pub async fn list() {
    let _ = std::env::var("PORT");
    todo!("later")
} }
fn app() -> axum::Router {
    let _ = std::env::var("PORT");
    axum::Router::new().route("/", axum::routing::get(api::list))
}
#[cfg(test)]
mod checks;
"#;
    let checks = format!("pub async fn list() {{ panic!() }}\n{}", app("list"));
    let (_temp, options) = project(&[("src/lib.rs", source), ("src/checks.rs", &checks)])?;
    let report = run_check(&ScanOptions {
        profile: Some(Profile::Prod),
        ..options
    })?;
    let findings = report
        .diagnostics
        .iter()
        .map(|d| d.id.as_str())
        .filter(|id| matches!(*id, "AXD7002" | "AXD8003" | "AXD8004"))
        .collect::<Vec<_>>();
    assert_eq!(findings, ["AXD7002", "AXD8003"]);
    Ok(())
}

fn app(handler: &str) -> String {
    format!("fn app() -> axum::Router {{ axum::Router::new().route(\"/\", axum::routing::get({handler})) }}")
}

fn finding_files(
    options: &ScanOptions,
    rule: &str,
) -> Result<Vec<Utf8PathBuf>, Box<dyn std::error::Error>> {
    let mut files = run_check(options)?
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.id == rule)
        .map(|diagnostic| diagnostic.span.map(|span| span.file).ok_or("missing span"))
        .collect::<Result<Vec<_>, _>>()?;
    files.sort();
    Ok(files)
}

#[test]
fn binary_handlers_resolve_from_each_cargo_root() -> Result<(), Box<dyn std::error::Error>> {
    let routes = r#"mod handlers;
fn app() -> Router {
    Router::new().route("/relative", get(handlers::list))
        .route("/rooted", get(crate::handlers::list))
}"#;
    let handler = r#"pub async fn list() -> String { std::env::var("X").unwrap() }"#;
    let (_temp, options) = project(&[
        (
            "Cargo.toml",
            "[package]\nname = 'service'\nversion = '0.1.0'\nedition = '2021'\n\
             [dependencies]\naxum = '0.8'\n\
             [[bin]]\nname = 'custom'\npath = 'tools/api/start.rs'\n",
        ),
        (
            "axum-doctor.toml",
            "[paths]\ninclude = ['src/**/*.rs', 'tools/**/*.rs']\n",
        ),
        ("src/bin/server.rs", routes),
        ("src/bin/handlers.rs", handler),
        ("src/bin/admin/main.rs", routes),
        ("src/bin/admin/handlers.rs", handler),
        ("tools/api/start.rs", routes),
        ("tools/api/handlers.rs", handler),
        ("src/bin/other/main.rs", "mod handlers;"),
        ("src/bin/other/handlers.rs", handler),
    ])?;
    let (snapshot, _) = build_project_snapshot(&options)?;
    let routes = snapshot.route_index.routes;
    assert_eq!(routes.len(), 6);
    for route in routes {
        assert_eq!(route.confidence, Confidence::High, "{route:?}");
        assert_eq!(
            route.handler_qualified_path.as_deref(),
            Some("handlers::list")
        );
    }
    assert_eq!(
        finding_files(&options, "AXD7002")?,
        [
            "src/bin/admin/handlers.rs",
            "src/bin/handlers.rs",
            "tools/api/handlers.rs"
        ]
    );
    Ok(())
}

#[test]
fn shared_routes_resolve_imports_in_each_binary() -> Result<(), Box<dyn std::error::Error>> {
    let entry = r#"mod handlers;
#[path = "../../routes.rs"] mod routes;"#;
    let handler = r#"pub async fn list() -> String { std::env::var("X").unwrap() }"#;
    let (_temp, options) = project(&[
        ("src/bin/one/main.rs", entry),
        ("src/bin/one/handlers.rs", handler),
        ("src/bin/two/main.rs", entry),
        ("src/bin/two/handlers.rs", handler),
        (
            "src/routes.rs",
            &format!("use crate::handlers::list as show;\n{}", app("show")),
        ),
    ])?;
    let (snapshot, _) = build_project_snapshot(&options)?;
    assert_eq!(snapshot.route_index.routes.len(), 1);
    assert_eq!(
        snapshot
            .cache_key
            .files
            .iter()
            .filter(|file| file.path == "src/routes.rs")
            .count(),
        1
    );
    assert_eq!(
        finding_files(&options, "AXD7002")?,
        ["src/bin/one/handlers.rs", "src/bin/two/handlers.rs"]
    );
    Ok(())
}

#[test]
fn library_names_resolve_in_the_callers_package() -> Result<(), Box<dyn std::error::Error>> {
    let manifest = |name: &str| {
        format!(
        "[package]\nname = '{name}'\nversion = '0.1.0'\n[lib]\nname = 'api'\n[dependencies]\naxum = '0.8'\n"
    )
    };
    let library = r#"pub async fn list() -> String { std::env::var("X").unwrap() }"#;
    let (_temp, mut options) = project(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['a', 'b']\nresolver = '2'",
        ),
        ("a/Cargo.toml", &manifest("a")),
        ("a/src/lib.rs", library),
        ("a/src/main.rs", &app("api::list")),
        ("b/Cargo.toml", &manifest("b")),
        ("b/src/lib.rs", library),
        ("b/src/main.rs", &app("api::list")),
    ])?;
    options.workspace = true;
    assert_eq!(
        finding_files(&options, "AXD7002")?,
        ["a/src/lib.rs", "b/src/lib.rs"]
    );
    Ok(())
}

#[test]
fn a_binary_can_declare_a_library_module_through_cfg_if() -> Result<(), Box<dyn std::error::Error>>
{
    let (_temp, options) = project(&[
        ("src/lib.rs", "pub mod handlers;"),
        (
            "src/main.rs",
            r#"cfg_if::cfg_if! { if #[cfg(unix)] { mod handlers; } }
fn app() -> Router { Router::new().route("/", get(crate::handlers::list)) }"#,
        ),
        (
            "src/handlers.rs",
            r#"pub async fn list() { std::env::var("X"); }"#,
        ),
    ])?;
    let (snapshot, _) = build_project_snapshot(&options)?;
    assert_eq!(snapshot.route_index.routes[0].confidence, Confidence::High);
    assert_eq!(finding_files(&options, "AXD7002")?, ["src/handlers.rs"]);
    Ok(())
}

#[test]
fn scanned_modules_survive_missing_declarations() -> Result<(), Box<dyn std::error::Error>> {
    let (_temp, options) = project(&[
        ("src/lib.rs", ""),
        ("axum-doctor.toml", "[paths]\nexclude = ['src/api/mod.rs']"),
        (
            "src/main.rs",
            r#"mod api;
cfg_if::cfg_if! { if #[cfg(unix)] { mod handlers; } }
fn app() -> Router { Router::new().route("/", get(handlers::list))
    .route("/other", get(crate::api::items::list)) }"#,
        ),
        ("src/api/mod.rs", "pub mod items;"),
        (
            "src/api/items.rs",
            r#"pub async fn list() { std::env::var("Y"); }"#,
        ),
        (
            "src/handlers.rs",
            r#"pub async fn list() { std::env::var("X"); }"#,
        ),
    ])?;
    assert_eq!(
        finding_files(&options, "AXD7002")?,
        ["src/api/items.rs", "src/handlers.rs"]
    );
    Ok(())
}

#[test]
fn a_filtered_library_does_not_claim_the_binarys_macro_modules(
) -> Result<(), Box<dyn std::error::Error>> {
    let (_temp, options) = project(&[
        (
            "axum-doctor.toml",
            "[paths]\nexclude = ['src/lib.rs']\n[rules]\nAXD9001 = 'warn'",
        ),
        ("src/lib.rs", ""),
        (
            "src/main.rs",
            r#"cfg_if::cfg_if! { if #[cfg(unix)] { mod handlers; } }
fn app() -> Router { Router::new().route("/items", post(handlers::create)) }"#,
        ),
        (
            "src/handlers.rs",
            r#"pub async fn create(user: CurrentUser) { std::env::var("X"); }"#,
        ),
    ])?;
    assert_eq!(finding_files(&options, "AXD7002")?, ["src/handlers.rs"]);
    assert!(finding_files(&options, "AXD9001")?.is_empty());
    Ok(())
}

#[test]
fn declared_modules_take_precedence_over_unused_files() -> Result<(), Box<dyn std::error::Error>> {
    let handler = r#"pub async fn list() { std::env::var("X"); }"#;
    for (declaration, expected) in [
        (
            r#"#[path = "live.rs"] mod handlers;"#.to_owned(),
            "src/live.rs",
        ),
        (format!("mod handlers {{ {handler} }}"), "src/main.rs"),
    ] {
        let (_temp, options) = project(&[
            (
                "src/main.rs",
                &format!("{declaration}\n{}", app("handlers::list")),
            ),
            ("src/live.rs", handler),
            ("src/handlers.rs", "pub async fn list() {}"),
        ])?;
        assert_eq!(finding_files(&options, "AXD7002")?, [expected]);
    }
    Ok(())
}

#[test]
fn every_conditional_handler_must_have_an_extractor() -> Result<(), Box<dyn std::error::Error>> {
    for (arg, expected) in [("user: CurrentUser", 0), ("", 1)] {
        let (_temp, options) = project(&[
            ("axum-doctor.toml", "[rules]\nAXD9001 = 'warn'"),
            (
                "src/main.rs",
                r#"mod handlers;
fn app() -> Router { Router::new().route("/items", post(handlers::create)) }"#,
            ),
            (
                "src/handlers.rs",
                &format!(
                    r#"#[cfg(unix)] pub async fn create(user: CurrentUser) {{}}
                #[cfg(not(unix))] pub async fn create({arg}) {{}}"#
                ),
            ),
        ])?;
        assert_eq!(finding_files(&options, "AXD9001")?.len(), expected);
    }
    Ok(())
}

#[test]
fn unresolved_names_stay_local_to_the_binary() -> Result<(), Box<dyn std::error::Error>> {
    let handlers = "mod handlers { pub async fn list() {} }";
    for name in ["list", "handlers::list", "crate::handlers::list"] {
        assert_eq!(
            resolved_handlers(&[("src/main.rs", handlers), ("src/bin/client.rs", &app(name))])?,
            [("src/bin/client.rs".to_owned(), None)],
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn auth_extractors_only_apply_in_their_own_binary() -> Result<(), Box<dyn std::error::Error>> {
    let routes = r#"mod handlers;
fn app() -> Router { Router::new().route("/items", post(handlers::create)) }"#;
    let (_temp, options) = project(&[
        ("axum-doctor.toml", "[rules]\nAXD9001 = 'warn'"),
        ("src/bin/admin/main.rs", routes),
        (
            "src/bin/admin/handlers.rs",
            "pub async fn create(user: CurrentUser) {}",
        ),
        ("src/bin/store/main.rs", routes),
        ("src/bin/store/handlers.rs", "pub async fn create() {}"),
    ])?;
    assert_eq!(
        finding_files(&options, "AXD9001")?,
        ["src/bin/store/main.rs"]
    );
    Ok(())
}

/// Scans one workspace in which each source is the root of its own crate with one route.
fn assert_crate_handlers(
    cases: &[(String, Option<&str>)],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut members = Vec::new();
    let mut files = Vec::new();
    for (index, (source, _)) in cases.iter().enumerate() {
        let member = format!("case_{index}");
        files.push((
            format!("{member}/Cargo.toml"),
            format!(
                "[package]\nname = '{member}'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n"
            ),
        ));
        files.push((format!("{member}/src/lib.rs"), source.clone()));
        members.push(member);
    }
    files.push((
        "Cargo.toml".to_owned(),
        format!("[workspace]\nmembers = {members:?}\nresolver = '2'\n"),
    ));
    let files = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let handlers = resolved_handlers(&files)?;
    assert_eq!(handlers.len(), cases.len(), "{handlers:?}");
    for (index, (source, expected)) in cases.iter().enumerate() {
        let file = format!("case_{index}/src/lib.rs");
        let actual = handlers
            .iter()
            .filter(|(path, _)| *path == file)
            .map(|(_, handler)| handler.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(actual, [*expected], "{source}");
    }
    Ok(())
}

fn assert_handlers(cases: &[Case]) -> Result<(), Box<dyn std::error::Error>> {
    let mut root = String::new();
    let mut files = Vec::new();
    for (index, (items, handler, _)) in cases.iter().enumerate() {
        root.push_str(&format!("mod case_{index};\n"));
        let source = if items.contains("APP") {
            items.replace("APP", &app(handler))
        } else {
            format!("{items}\n{}", app(handler))
        };
        let path = format!("src/case_{index}.rs");
        files.push((path, format!("{HANDLERS}{source}")));
    }
    files.push(("src/lib.rs".to_owned(), root));
    let files = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect::<Vec<_>>();
    let handlers = resolved_handlers(&files)?;

    let mut failures = Vec::new();
    for (index, (items, handler, expected)) in cases.iter().enumerate() {
        let file = format!("src/case_{index}.rs");
        let (_, actual) = handlers
            .iter()
            .find(|(path, _)| *path == file)
            .ok_or_else(|| format!("no route for `{handler}` with {items}"))?;
        let expected = expected.map(|path| format!("case_{index}::{path}"));
        if *actual != expected {
            failures.push(format!(
                "{items}\n`{handler}`: expected {expected:?}, found {actual:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    Ok(())
}

#[test]
fn a_glob_reexport_provides_the_visible_names_of_its_module(
) -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "mod api { pub use super::users::*; }",
            "api::list",
            Some("users::list"),
        ),
        (
            "mod api { pub use super::users::*; }",
            "api::nested::show",
            Some("users::nested::show"),
        ),
        (
            "mod api { pub use super::inner::*; } mod inner { pub(crate) use super::users::*; }",
            "api::list",
            Some("users::list"),
        ),
        (
            "mod api { mod health { pub async fn health() {} } pub use health::*; }",
            "api::health",
            Some("api::health::health"),
        ),
        (
            "mod source {
                mod deep { pub async fn show() {} }
                pub mod nested { pub use super::deep::show; }
            }
            mod api { pub use super::source::*; }",
            "api::nested::show",
            Some("source::deep::show"),
        ),
        ("use users::*;", "nested::show", Some("users::nested::show")),
        (
            "mod api { pub use super::other::*; } mod other { pub use super::api::*; }",
            "api::list",
            None,
        ),
    ])
}

#[test]
fn a_glob_does_not_provide_names_hidden_from_it() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "mod api { pub use super::users::*; pub use super::admins::*; }",
            "api::hidden",
            Some("admins::hidden"),
        ),
        (
            "mod api { pub use super::users::*; pub use sdk::*; }",
            "api::hidden",
            None,
        ),
        (
            "mod outer { pub mod inner { pub(super) use super::super::users::list; } }
            mod api { pub use super::outer::inner::*; pub use sdk::*; }",
            "api::list",
            None,
        ),
        (
            "mod outer { pub mod inner { pub(super) use super::super::users::*; } }
            mod api { pub use super::outer::inner::*; pub use sdk::*; }",
            "api::list",
            None,
        ),
        (
            "mod source { mod nested { pub async fn show() {} } }
            mod api { pub use super::source::*; pub use sdk::*; }",
            "api::nested::show",
            None,
        ),
        (
            "mod outer {
                pub mod source { pub(super) async fn list() {} }
                pub mod relay { pub use super::source::*; }
            }
            mod api { pub use super::outer::relay::*; pub use sdk::*; }",
            "api::list",
            None,
        ),
    ])
}

#[test]
fn an_explicit_name_wins_over_a_glob() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "mod api { pub use super::users::*; pub use super::admins::list; }",
            "api::list",
            Some("admins::list"),
        ),
        (
            "mod api { pub use super::users::*; pub async fn list() {} }",
            "api::list",
            Some("api::list"),
        ),
        (
            "mod api { pub use super::users::*; pub use sdk::list; }",
            "api::list",
            None,
        ),
        (
            "mod api { pub use super::users::*; pub const list: fn() = sdk::list; }",
            "api::list",
            None,
        ),
        (
            "mod limits { const list: u8 = 1; }
            mod api { pub use super::limits::*; pub use super::users::*; }",
            "api::list",
            Some("users::list"),
        ),
        (
            "mod api { pub use super::users::*; pub mod nested { pub use sdk::show; } }",
            "api::nested::show",
            None,
        ),
        ("use users::*; async fn list() {}", "list", Some("list")),
        (
            "use users::*; use admins::list;",
            "list",
            Some("admins::list"),
        ),
    ])
}

#[test]
fn an_absolute_path_names_an_external_crate() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "pub mod sdk { pub async fn list() {} } mod api { pub use ::sdk::*; }",
            "api::list",
            None,
        ),
        (
            "pub mod sdk { pub(crate) use super::users::list; }",
            "::sdk::list",
            None,
        ),
        (
            "pub mod sdk { pub use super::users::list; }",
            "::sdk::list",
            None,
        ),
    ])
}

#[test]
fn handlers_follow_function_imports_in_their_namespace() -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        (
            "use users::*;",
            "use crate::admins::list;",
            "list",
            Some("admins::list"),
        ),
        (
            "use users::list;",
            "use crate::admins::*;",
            "list",
            Some("admins::list"),
        ),
        (
            "use users::list;",
            "use crate::admins::*; use crate::users::*;",
            "list",
            None,
        ),
        (
            "mod other { pub async fn remote() {} }",
            "use ::sdk::remote;",
            "remote",
            None,
        ),
        (
            "",
            "use crate::admins as api; use api::list;",
            "list",
            Some("admins::list"),
        ),
        (
            "",
            "use crate::admins as api;",
            "api::list",
            Some("admins::list"),
        ),
        (
            "mod api { pub use crate::users::*; }",
            "use crate::admins as api;",
            "api::list",
            Some("admins::list"),
        ),
        (
            "pub mod sdk { pub use crate::users::list; }",
            "use ::sdk::list as remote;",
            "remote",
            None,
        ),
        (
            "mod v1 { pub async fn index() {} } mod v2 { pub async fn index() {} }
            pub use v2::index;",
            "use crate::v2 as v1; use v1::index;",
            "index",
            Some("v2::index"),
        ),
        (
            "mod names { pub async fn users() {} }",
            "use crate::names::users;",
            "users::list",
            Some("users::list"),
        ),
        (
            "",
            "use users::list as users;",
            "users",
            Some("users::list"),
        ),
        (
            "",
            "use users::list as users;",
            "users::list",
            Some("users::list"),
        ),
    ]
    .map(|(items, import, handler, expected)| {
        let source = format!(
            "{HANDLERS}{items}
            fn app() -> axum::Router {{
                {import}
                axum::Router::new().route(\"/\", axum::routing::get({handler}))
            }}"
        );
        (source, expected)
    });
    assert_crate_handlers(&cases)
}

#[test]
fn nested_imports_shadow_outer_imports_only_inside_the_block(
) -> Result<(), Box<dyn std::error::Error>> {
    let source = format!(
        "{HANDLERS}
        fn app() -> axum::Router {{
            use crate::users::list;
            let router = {{
                use crate::admins::*;
                axum::Router::new().route(\"/admins\", axum::routing::get(list))
            }};
            router.route(\"/users\", axum::routing::get(list))
        }}"
    );
    let (_temp, options) = project(&[("src/lib.rs", &source)])?;
    let (snapshot, _) = build_project_snapshot(&options)?;
    let mut routes = snapshot
        .route_index
        .routes
        .iter()
        .map(|route| (route.path.as_str(), route.handler_qualified_path.as_deref()))
        .collect::<Vec<_>>();
    routes.sort();
    assert_eq!(
        routes,
        [
            ("/admins", Some("admins::list")),
            ("/users", Some("users::list"))
        ]
    );
    Ok(())
}

#[test]
fn a_route_added_to_another_router_uses_the_names_where_it_is_written(
) -> Result<(), Box<dyn std::error::Error>> {
    let source = format!(
        "{HANDLERS}
        mod base {{
            mod handlers {{ pub use crate::admins::*; }}
            pub fn router() -> axum::Router {{ axum::Router::new() }}
        }}
        mod handlers {{ pub use crate::users::*; }}
        fn app() -> axum::Router {{
            base::router().route(\"/\", axum::routing::get(handlers::list))
        }}"
    );
    assert_eq!(
        resolved_handlers(&[("src/lib.rs", &source)])?,
        [("src/lib.rs".to_owned(), Some("users::list".to_owned()))]
    );
    Ok(())
}

#[test]
fn an_unbound_name_matches_the_only_function_that_has_it() -> Result<(), Box<dyn std::error::Error>>
{
    assert_handlers(&[
        ("mod a { pub async fn once() {} }", "once", Some("a::once")),
        (
            "mod a { pub async fn twice() {} } mod b { pub async fn twice() {} }",
            "twice",
            None,
        ),
    ])
}

#[test]
fn globs_that_provide_different_functions_stay_unresolved() -> Result<(), Box<dyn std::error::Error>>
{
    assert_handlers(&[(
        "mod api {
            #[cfg(feature = \"a\")] pub use super::users::*;
            #[cfg(not(feature = \"a\"))] pub use super::admins::*;
        }",
        "api::list",
        None,
    )])
}

#[test]
fn a_library_function_does_not_replace_a_name_the_binary_gets_from_a_glob(
) -> Result<(), Box<dyn std::error::Error>> {
    let library = format!("pub async fn list() {{}}\n{HANDLERS}");
    let binary = format!(
        "mod routes {{ pub async fn list() {{}} }} use routes::*;\n{}",
        app("list")
    );
    assert_eq!(
        resolved_handlers(&[("src/lib.rs", &library), ("src/main.rs", &binary)])?,
        [("src/main.rs".to_owned(), Some("routes::list".to_owned()))]
    );
    Ok(())
}

#[test]
fn globs_of_unknown_modules_do_not_multiply_the_search() -> Result<(), Box<dyn std::error::Error>> {
    let external = (0..40)
        .map(|index| format!("pub use sdk_{index}::*;"))
        .collect::<String>();
    let source = format!(
        "{HANDLERS} mod api {{ {external} pub use super::users::*; }}\n{}",
        app("api::list")
    );
    assert_eq!(
        resolved_handlers(&[("src/lib.rs", &source)])?,
        [("src/lib.rs".to_owned(), Some("users::list".to_owned()))]
    );
    Ok(())
}

#[test]
fn a_reexport_cycle_resolves_from_any_module_in_any_order() -> Result<(), Box<dyn std::error::Error>>
{
    let cycle = "
        mod items { pub async fn list() {} pub mod nested { pub async fn show() {} } }
        mod unrelated { pub async fn index() {} }
        mod a { pub use super::b::*; pub use super::items::*; }
        mod b { pub use super::c::*; }
        mod c { pub use super::d::*; pub use super::a::*; pub use super::unrelated::*; }
        mod d { pub use super::c::*; }";
    let mut source = String::new();
    let mut expected = Vec::new();
    for first in ["a", "b", "c", "d"] {
        for second in ["a", "b", "c", "d"] {
            let order = format!("{first}_then_{second}");
            let mut routes = String::new();
            for name in ["list", "nested::show"] {
                for module in [first, second] {
                    routes += &format!(".route(\"/\", axum::routing::get({module}::{name}))");
                    let handler = format!("{order}::items::{name}");
                    expected.push(("src/lib.rs".to_owned(), Some(handler)));
                }
            }
            source += &format!(
                "mod {order} {{ {cycle} fn app() -> axum::Router {{ axum::Router::new(){routes} }} }}"
            );
        }
    }
    assert_eq!(resolved_handlers(&[("src/lib.rs", &source)])?, expected);
    Ok(())
}

#[test]
fn restricted_reexports_resolve_like_public_ones() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "mod api { pub(crate) use super::users::list; }",
            "api::list",
            Some("users::list"),
        ),
        (
            "mod api { pub(super) use super::users::nested as v1; }",
            "api::v1::show",
            Some("users::nested::show"),
        ),
        (
            "mod api { pub(in super::super) use super::users::list as index; }",
            "api::index",
            Some("users::list"),
        ),
    ])
}

#[test]
fn a_restricted_reexport_does_not_replace_a_module_in_scope(
) -> Result<(), Box<dyn std::error::Error>> {
    let source = format!(
        "{HANDLERS}
        mod api {{ pub mod v1 {{ pub(crate) use crate::admins::list; }} }}
        mod router {{
            mod api {{ pub use crate::users as v1; }}
            {}
        }}",
        app("api::v1::list")
    );
    assert_eq!(
        resolved_handlers(&[("src/lib.rs", &source)])?,
        [("src/lib.rs".to_owned(), Some("users::list".to_owned()))]
    );
    Ok(())
}

#[test]
fn production_code_ignores_test_only_names() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "#[cfg(test)] pub use self::users as backend;
            #[cfg(not(test))] pub use self::admins as backend;",
            "backend::list",
            Some("admins::list"),
        ),
        (
            "mod api {
                #[cfg(test)] pub use super::users::list;
                #[cfg(not(test))] pub use super::admins::list;
            }",
            "api::list",
            Some("admins::list"),
        ),
        (
            "mod api {
                #[cfg(test)] pub use super::users::list;
                #[cfg(not(test))] pub use sdk::list;
            }",
            "api::list",
            None,
        ),
        (
            "mod api {
                #[cfg(test)] pub use super::users::*;
                #[cfg(not(test))] pub use sdk::*;
            }",
            "api::list",
            None,
        ),
        (
            "mod api { #[cfg(test)] pub async fn list() {} pub use super::users::*; }",
            "api::list",
            Some("users::list"),
        ),
    ])
}

#[test]
fn production_routes_resolve_only_production_reexports() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "",
            "#[cfg(test)] users::list, admins::list",
            Some("admins::list"),
        ),
        (
            "#[cfg(test)] mod tests { pub async fn local_only() {} }",
            "local_only",
            None,
        ),
        (
            "#[cfg(not(test))] pub use self::users as backend;
            #[cfg(not(test))] mod routes { APP }",
            "super::backend::list",
            Some("users::list"),
        ),
        (
            "#[cfg(test)] pub use self::users as backend;
            #[cfg(not(test))] pub use self::admins as backend;
            #[cfg(not(test))] mod routes { APP }",
            "super::backend::list",
            Some("admins::list"),
        ),
        (
            "mod api { #[cfg(test)] pub use super::users::list; pub use super::admins::*; }
            #[cfg(not(test))] APP",
            "api::list",
            Some("admins::list"),
        ),
    ])
}

#[test]
fn local_modules_inherit_their_functions_test_context() -> Result<(), Box<dyn std::error::Error>> {
    let local = r#"fn run() { #[path = "support.rs"] mod support; }"#;
    let support = app("handler");
    for (root, expected) in [
        (format!("#[test] {local}"), vec![]),
        (
            format!("#[cfg(test)] mod support; {local}"),
            vec![("src/support.rs".to_owned(), None)],
        ),
    ] {
        assert_eq!(
            resolved_handlers(&[("src/lib.rs", &root), ("src/support.rs", &support)])?,
            expected,
            "{root}"
        );
    }
    Ok(())
}

#[test]
fn a_test_only_file_stays_out_of_production() -> Result<(), Box<dyn std::error::Error>> {
    let root = format!(
        "#[cfg(test)] mod backend;
        #[cfg(not(test))] use sdk as backend;
        mod checks;
        {}",
        app("backend::list")
    );
    let checks = format!("#![cfg(test)]\nuse crate::backend::list;\n{}", app("list"));
    assert_eq!(
        resolved_handlers(&[
            ("src/lib.rs", &root),
            ("src/backend.rs", "pub async fn list() {}"),
            ("src/checks.rs", &checks),
        ])?,
        [("src/lib.rs".to_owned(), None)]
    );
    Ok(())
}
