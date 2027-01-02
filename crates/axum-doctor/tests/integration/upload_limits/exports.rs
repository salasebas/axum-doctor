use axum_doctor::Severity;

use super::{scan_files, scan_rule, Result};

const IMPORTS: &str = "
use axum::{routing::post, Router};
";

fn assert_severities(cases: &[(&str, &str, &[Severity])]) -> Result<()> {
    for (name, source, expected) in cases {
        let source = format!("{IMPORTS}\n{source}\npub async fn upload(mut form: axum::extract::Multipart) {{ form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?; }}");
        let severities = scan_rule("AXD3009", &source)?
            .into_iter()
            .map(|finding| finding.severity)
            .collect::<Vec<_>>();
        assert_eq!(severities, *expected, "{name}");
    }
    Ok(())
}

#[test]
fn a_factory_in_a_private_module_needs_a_public_path() -> Result<()> {
    for (export, expected) in [
        ("", &[][..]),
        ("pub(crate) use internal::app;", &[]),
        ("pub use internal::app as routes;", &[Severity::Warn]),
        ("pub use internal::*;", &[Severity::Warn]),
    ] {
        let source = format!(
            r#"mod internal {{
                use super::*;
                pub fn app() -> Router {{
                    Router::new().route("/jobs", post(super::upload))
                }}
            }}
            {export}"#
        );
        assert_severities(&[(export, &source, expected)])?;
    }
    Ok(())
}

#[test]
fn a_binary_module_is_not_an_export_of_the_library() -> Result<()> {
    let admin = format!(
        r#"{IMPORTS}
        pub fn app() -> Router {{ Router::new().route("/", post(upload)) }}
        async fn upload(mut form: axum::extract::Multipart) {{ form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?; }}"#
    );
    let findings = scan_files(
        "AXD3009",
        [
            ("lib.rs", ""),
            ("main.rs", "pub mod admin; fn main() {}"),
            ("admin.rs", &admin),
        ],
    )?;
    assert!(findings.is_empty(), "{findings:?}");
    Ok(())
}

#[test]
fn library_factories_need_an_exported_function_or_type() -> Result<()> {
    assert_severities(&[
        (
            "a public method on a private type",
            r#"struct Hidden;
            impl Hidden { pub fn router() -> Router { Router::new().route("/", post(upload)) } }"#,
            &[],
        ),
        (
            "a re-exported owner",
            r#"mod server { use super::*;
                pub struct Server;
                impl Server { pub fn router(&self) -> Router { Router::new().route("/", post(super::upload)) } }
            }
            pub use server::Server as App;"#,
            &[Severity::Warn],
        ),
        (
            "a re-export through a glob",
            r#"mod server { use super::*;
                mod users { use super::*; pub fn app() -> Router { Router::new().route("/", post(upload)) }
                    async fn upload(mut form: axum::extract::Multipart) { form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?; }
                }
                pub use users::app;
            }
            pub use server::*;"#,
            &[Severity::Warn],
        ),
        (
            "a re-exported module",
            r#"mod internal {
                pub mod api { use super::super::*; pub fn app() -> Router { Router::new().route("/", post(super::super::upload)) } }
            }
            pub use internal::api;"#,
            &[Severity::Warn],
        ),
        (
            "a public trait implementation",
            r#"pub trait Api { fn router(&self) -> Router; }
            pub struct Server;
            impl Api for Server { fn router(&self) -> Router { Router::new().route("/", post(upload)) } }"#,
            &[Severity::Warn],
        ),
        (
            "discarding one instance does not hide a public factory",
            r#"pub fn app() -> Router { Router::new().route("/", post(upload)) }
            pub fn dump() { let _app = app(); }"#,
            &[Severity::Warn],
        ),
        (
            "a covered mount accounts for the factory",
            r#"pub fn app() -> Router { Router::new().route("/", post(upload)) }
            pub fn outer() -> Router { Router::new().nest("/api", app()).layer(axum::extract::DefaultBodyLimit::disable()) }"#,
            &[],
        ),
    ])
}

#[test]
fn imports_preserve_public_factories_and_uncertain_mounts() -> Result<()> {
    assert_severities(&[
        (
            "owner imported from the parent",
            r#"pub struct Server;
            mod routes { use super::*;
                impl Server { pub fn router(&self) -> Router {
                    Router::new().route("/", post(super::upload))
                } }
            }"#,
            &[Severity::Warn],
        ),
        (
            "a local private owner takes precedence over the glob",
            r#"pub struct Server;
            mod routes { use super::*; struct Server;
                impl Server { pub fn router(&self) -> Router {
                    Router::new().route("/", post(super::upload))
                } }
            }"#,
            &[],
        ),
        (
            "a method called inside a macro",
            r#"struct Server;
            impl Server { fn build_service(&self) -> Router { Router::new().route("/", post(upload)) } }
            async fn run(s: Server) {
                tokio::select! { r = axum::serve(l, s.build_service()) => r, _ = stop() => Ok(()) }
            }"#,
            &[],
        ),
        (
            "a function export does not expose its namesake module",
            r#"mod router { use super::*;
                pub fn router() -> Router { Router::new().route("/", post(super::upload)) }
                pub fn internal() -> Router { Router::new().route("/internal", post(super::upload)) }
            }
            pub use router::router;"#,
            &[Severity::Warn],
        ),
        (
            "public re-export through a private alias",
            r#"mod a { pub mod b { use super::super::*; pub fn app() -> Router {
                Router::new().route("/", post(super::super::upload))
            } } }
            use a::b as c;
            pub use c::app;"#,
            &[Severity::Warn],
        ),
        (
            "ambiguous re-exports cannot prove a missing limit",
            r#"pub mod a { use super::*; pub fn app() -> Router { Router::new().route("/a", post(super::upload)) } }
            pub mod b { use super::*; pub fn app() -> Router { Router::new().route("/b", post(super::upload)) } }
            mod all { #[cfg(x)] pub use super::a::app; #[cfg(not(x))] pub use super::b::app; }
            pub async fn run() { axum::serve(l, all::app().layer(axum::extract::DefaultBodyLimit::disable())).await; }"#,
            &[],
        ),
        (
            "an unrelated public factory retains its warning",
            r#"pub fn app() -> Router { Router::new().route("/", post(upload)) }
            async fn run() { sdk::app().await; }"#,
            &[Severity::Warn],
        ),
    ])
}
