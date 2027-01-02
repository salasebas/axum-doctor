#[path = "support/lockfile.rs"]
mod lockfile;

use std::fs;

use axum_doctor::{run_check, Diagnostic, Profile, ScanOptions, Severity};
use camino::Utf8PathBuf;
use lockfile::lock_dependencies;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn scan(source: &str) -> Result<Vec<Diagnostic>> {
    scan_files([("lib.rs", source)])
}

fn scan_files<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Vec<Diagnostic>> {
    let temp = tempfile::tempdir()?;
    let root =
        Utf8PathBuf::from_path_buf(temp.path().to_owned()).map_err(|_| "non-UTF8 fixture path")?;
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        include_str!("../fixtures/request_body_defaults/Cargo.toml"),
    )?;
    fs::write(
        root.join("axum-doctor.toml"),
        "[rules]\nAXD3004 = { enabled = true }\n",
    )?;
    for (file, source) in files {
        fs::write(root.join("src").join(file), source)?;
    }
    lock_dependencies(root.as_std_path())?;
    let report = run_check(&ScanOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        profile: Some(Profile::Prod),
        ..ScanOptions::default()
    })?;
    Ok(report
        .diagnostics
        .into_iter()
        .filter(|d| d.id == "AXD3004")
        .collect())
}

fn body_limit_warning(source: &str) -> Result<Diagnostic> {
    let mut findings = scan(source)?.into_iter();
    let finding = findings.next().ok_or("missing AXD3004")?;
    assert!(findings.next().is_none());
    assert_eq!(finding.severity, Severity::Warn);
    Ok(finding)
}

#[test]
fn body_limit_evidence_respects_layer_order() -> Result<()> {
    let finding = body_limit_warning(
        r#"
use axum::{Json, Router, extract::DefaultBodyLimit as Limit, routing::post};
use tower::ServiceBuilder;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::ServiceBuilderExt;

async fn save(_: Json<String>) {}

pub fn router() -> Router {
    Router::new()
        .route("/inner-max", post(save).layer(Limit::max(12)).layer(Limit::disable()))
        .route("/inner-off", post(save).layer(Limit::disable()).layer(Limit::max(12)))
        .route("/builder-max", post(save).layer(
            ServiceBuilder::new().layer(Limit::disable()).layer(Limit::max(12))))
        .route("/builder-off", post(save).layer(
            ServiceBuilder::new().layer(Limit::max(12)).layer(Limit::disable())))
        .route("/capped", post(save).layer(Limit::disable()).layer(RequestBodyLimitLayer::new(12)))
        .route("/capped-builder", post(save).layer(
            ServiceBuilder::new().request_body_limit(12).layer(Limit::disable())))
}
"#,
    )?;
    assert_eq!(finding.evidence.len(), 1, "{finding:?}");
    let routes = finding
        .evidence
        .iter()
        .find(|e| e.kind == "routes")
        .ok_or("missing AXD3004 routes")?;
    assert!(routes.value.contains("/inner-off"), "{routes:?}");
    assert!(routes.value.contains("/builder-off"), "{routes:?}");
    for excluded in ["/inner-max", "/builder-max", "/capped"] {
        assert!(!routes.value.contains(excluded), "{routes:?}");
    }
    Ok(())
}

#[test]
fn body_limits_separate_unresolved_methods() -> Result<()> {
    let finding = body_limit_warning(
        r#"
use axum::{Form, Router, extract::DefaultBodyLimit, routing::{get, post}};

async fn form(_: Form<Data>) {}
async fn save(_: Option<axum::Json<Data>>) {}

pub fn router(flag: bool) -> Router {
    let mut app = Router::new().route("/conditional", post(save));
    if flag { app = app.layer(DefaultBodyLimit::disable()); }
    app.route("/form", get(form).post(form).layer(DefaultBodyLimit::disable()))
        .route("/parts", post(|_: axum::extract::Query<Data>| async {}))
        .route("/late", get(|| async {}).layer(DefaultBodyLimit::disable()).post(save))
        .route("/external", post(sdk::save))
}
"#,
    )?;
    let evidence = |kind: &str| {
        finding
            .evidence
            .iter()
            .find(|e| e.kind == kind)
            .map(|e| &e.value)
    };
    let routes = evidence("routes").ok_or("missing confirmed routes")?;
    let unresolved = evidence("unresolved").ok_or("missing unresolved routes")?;
    assert!(routes.contains("POST /form"), "{routes}");
    assert!(!routes.contains("GET /form"), "{routes}");
    for path in ["/external", "/conditional"] {
        assert!(unresolved.contains(path), "{unresolved}");
        assert!(!routes.contains(path), "{routes}");
    }
    for path in ["/parts", "/late"] {
        assert!(
            !routes.contains(path) && !unresolved.contains(path),
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn service_policies() -> Result<()> {
    use Severity::{Info, Warn};
    let cases = [
        (
            "optional maximum",
            "if flag { app = app.layer(Limit::max(20)); }",
            None,
        ),
        (
            "optional cap",
            "if flag { app = app.layer(Cap::new(20)); }",
            None,
        ),
        (
            "optional layer",
            "app = app.layer(tower::util::option_layer(flag.then_some(Limit::max(20))));",
            None,
        ),
        (
            "optional maximum inside disable",
            "if flag { app = app.layer(Limit::max(20)); } app = app.layer(Limit::disable());",
            Some(Info),
        ),
        (
            "disabled in both branches",
            "if flag { app = app.layer(Limit::disable()); } app = app.layer(Limit::disable());",
            Some(Warn),
        ),
        (
            "opaque stack",
            "app = app.layer(sdk::stack().layer(TraceLayer::new_for_http()));",
            Some(Info),
        ),
        (
            "opaque stack after disable",
            "app = app.layer(Limit::disable()).layer(sdk::stack().layer(TimeoutLayer::new(t)));",
            Some(Info),
        ),
        (
            "capped service",
            r#"app = app.route_service("/other", ServiceBuilder::new().request_body_limit(20).service(sdk::service()));"#,
            None,
        ),
        (
            "capped method router",
            r#"app = app.route_service("/other", ServiceBuilder::new().request_body_limit(20).service(post(save).layer(Limit::disable())));"#,
            None,
        ),
        (
            "capped method router registered via post_service",
            r#"app = app.route("/other", post_service(ServiceBuilder::new().request_body_limit(20).service(post(save))));"#,
            None,
        ),
        (
            "uncapped opaque service",
            r#"app = app.route_service("/other", ServiceBuilder::new().service(sdk::service()));"#,
            Some(Info),
        ),
        (
            "tuple",
            "app = app.layer((Limit::max(20), Limit::disable()));",
            Some(Warn),
        ),
        (
            "disabled mount first",
            r#"app = app.nest("/a", items().layer(Limit::disable())).nest("/b", items()); if flag { app = app.layer(Limit::max(20)); }"#,
            Some(Warn),
        ),
        (
            "disabled mount last",
            r#"app = app.nest("/b", items()).nest("/a", items().layer(Limit::disable())); if flag { app = app.layer(Limit::max(20)); }"#,
            Some(Warn),
        ),
        (
            "both branches disable the same mount in different orders",
            r#"app = if flag {
                app.nest("/a", items().layer(Limit::disable())).nest("/b", items())
            } else {
                app.nest("/b", items()).nest("/a", items().layer(Limit::disable()))
            };"#,
            Some(Warn),
        ),
    ];
    let mut files = Vec::new();
    let mut root = String::new();
    for (i, (_, setup, _)) in cases.iter().enumerate() {
        root.push_str(&format!("pub mod case_{i};\n"));
        let source = format!(
            r#"
use axum::{{Json, Router, extract::DefaultBodyLimit as Limit, routing::{{post, post_service}}}};
use tower::ServiceBuilder;
use tower_http::{{ServiceBuilderExt, limit::RequestBodyLimitLayer as Cap, trace::TraceLayer}};
async fn save(_: Json<String>) {{}}
fn items() -> Router {{ Router::new().route("/items", post(save)) }}
pub fn router(flag: bool) -> Router {{
    let mut app = Router::new().route("/save", post(save));
    {setup}
    app
}}
"#
        );
        files.push((format!("case_{i}.rs"), source));
    }
    files.push(("lib.rs".into(), root));
    let findings = scan_files(
        files
            .iter()
            .map(|(name, src)| (name.as_str(), src.as_str())),
    )?;
    for (i, (case, _, expected)) in cases.iter().enumerate() {
        let file = format!("src/case_{i}.rs");
        let actual = findings
            .iter()
            .filter(|finding| {
                finding
                    .span
                    .as_ref()
                    .is_some_and(|span| span.file.as_str() == file)
            })
            .map(|finding| finding.severity)
            .collect::<Vec<_>>();
        assert_eq!(actual, expected.as_slice(), "{case}: {findings:?}");
    }
    Ok(())
}

#[test]
fn a_local_layer_constructor_preserves_the_default_limit() -> Result<()> {
    let findings = scan(
        r#"
use axum::{Json, Router, routing::post};
struct AuthLayer { key: String }
impl AuthLayer {
    fn new(key: String) -> Self { Self { key } }
}
async fn save(_: Json<String>) {}
pub fn router(key: String) -> Router {
    Router::new().route("/save", post(save)).layer(AuthLayer::new(key))
}
"#,
    )?;
    assert!(findings.is_empty(), "{findings:?}");
    Ok(())
}

#[test]
fn handler_names_do_not_mark_unrelated_factories_as_unresolved() -> Result<()> {
    let findings = scan(
        r#"
use axum::{Json, Router, routing::{get, post}};
mod pages { pub async fn index() {} }
pub fn pages() -> Router { Router::new().route("/", get(pages::index)) }
pub fn index() -> Router { Router::new().route("/save", post(save)) }
async fn save(_: Json<String>) {}
"#,
    )?;
    assert!(findings.is_empty(), "{findings:?}");
    Ok(())
}

#[test]
fn a_wrapper_that_can_also_read_the_body_is_not_parts_only() -> Result<()> {
    for implementations in [
        r#"impl<S, T: FromRequestParts<S>> FromRequestParts<S> for Timing<T> {}
           impl<S, T: FromRequest<S>> FromRequest<S> for Timing<T> {}"#,
        r#"impl<S> FromRequest<S> for Timing<Json<String>> {}
           impl<S, T: FromRequestParts<S>> FromRequestParts<S> for Timing<T> {}"#,
    ] {
        let findings = scan(&format!(
            r#"
use axum::{{Json, Router, extract::{{DefaultBodyLimit, FromRequest, FromRequestParts}}, routing::post}};
struct Timing<T>(T);
{implementations}
async fn save(_: Timing<Json<String>>) {{}}
pub fn router() -> Router {{
    Router::new().route("/save", post(save)).layer(DefaultBodyLimit::disable())
}}
"#
        ))?;
        let [finding] = findings.as_slice() else {
            return Err(format!("expected one unresolved wrapper: {findings:?}").into());
        };
        assert_eq!(finding.severity, Severity::Info);
        assert!(finding.evidence.iter().any(|e| {
            e.kind == "unresolved" && e.value.contains("POST /save") && e.value.contains("Timing")
        }));
    }
    Ok(())
}

#[test]
fn a_parts_impl_applies_only_to_its_owner() -> Result<()> {
    let findings = scan(
        r#"
use axum::{Json, Router, extract::{FromRequestParts, Query}, routing::{get, post}};
mod models { pub struct Claims; }
mod auth {
    use crate::models::Claims;
    impl<S> axum::extract::FromRequestParts<S> for Claims {}
}
struct Valid<T>(T);
impl<S, T> FromRequestParts<S> for Valid<Query<T>> {}
struct ValidatedQuery<T>(T);
impl<S, T> FromRequestParts<S> for ValidatedQuery<T> {}
struct Pair<T, U>(T, U);
impl<S, T> FromRequestParts<S> for Pair<T, T> {}
async fn me(_: models::Claims) {}
async fn custom(_: Valid<Json<String>>) {}
async fn list(_: ValidatedQuery<String>) {}
async fn pair(_: Pair<String, u32>) {}
pub fn router() -> Router {
    Router::new().route("/me", get(me)).route("/custom", post(custom))
        .route("/list", get(list)).route("/pair", get(pair))
}
"#,
    )?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one unresolved extractor: {findings:?}").into());
    };
    assert_eq!(finding.severity, Severity::Info);
    let unresolved = finding
        .evidence
        .iter()
        .find(|e| e.kind == "unresolved")
        .ok_or("missing unresolved input")?;
    assert!(unresolved.value.contains("/custom"), "{unresolved:?}");
    assert!(unresolved.value.contains("/pair"), "{unresolved:?}");
    assert!(!unresolved.value.contains("/list"), "{unresolved:?}");
    assert!(!unresolved.value.contains("/me"), "{unresolved:?}");
    Ok(())
}

#[test]
fn select_keeps_the_body_policy_of_a_generic_factory_uncertain() -> Result<()> {
    let findings = scan_files([(
        "main.rs",
        r#"
use axum::{Json, Router, routing::post};

fn app<T>() -> Router { Router::new().route("/items", post(save)) }
async fn save(_: Json<String>) {}
async fn main() {
    tokio::select! {
        _ = axum::serve(l, app::<Pg>()) => (),
        _ = stop() => (),
    }
}
"#,
    )])?;
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].severity, Severity::Info);
    Ok(())
}
