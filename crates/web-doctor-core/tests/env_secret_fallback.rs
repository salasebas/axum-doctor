#![cfg(feature = "rust-rules")]
#![expect(
    clippy::disallowed_methods,
    reason = "each test parses its own source text"
)]

use camino::Utf8Path;
use web_doctor_core::rust_rules::{env_secret_fallback, Source};
use web_doctor_core::{Diagnostic, RuleMetadata, RuleMetadataSpec};

fn metadata(spec: RuleMetadataSpec) -> RuleMetadata<()> {
    RuleMetadata::built_in(spec, (), "https://example.org/server")
}

fn source(text: &str) -> Source<'_> {
    Source {
        package: "server",
        path: Utf8Path::new("src/main.rs"),
        text,
    }
}

fn secret_fallbacks(body: &str) -> syn::Result<Vec<Diagnostic>> {
    let text = format!("use std::env; fn load() {{ {body} }}");
    let rule = metadata(env_secret_fallback::spec("SEC1"));
    Ok(env_secret_fallback::check(
        &rule,
        source(&text),
        &syn::parse_file(&text)?,
    ))
}

#[test]
fn secret_fallbacks_are_reported_without_their_value() -> Result<(), Box<dyn std::error::Error>> {
    let read = |name: &str, fallback: &str| format!(r#"env::var("{name}").{fallback};"#);
    let literal = r#"unwrap_or_else(|_| "hunter2".to_string())"#;
    for name in ["JWT_SECRET", "DB_PASSWORD", "ADMIN_TOKEN", "SIGNING_KEY"] {
        let findings = secret_fallbacks(&read(name, literal))?;
        assert_eq!(findings.len(), 1, "{name}");
        assert!(!serde_json::to_string(&findings)?.contains("hunter2"));
    }
    for quiet in [
        read("TOKEN_TTL", literal),
        read("TOKEN_URL", literal),
        read("PUBLIC_KEY", literal),
        read("JWT_SECRET", "unwrap_or_default()"),
        read("JWT_SECRET", r#"unwrap_or("".into())"#),
        read("JWT_SECRET", "unwrap_or_else(|_| random_secret())"),
        read("POSTGRES_PASSWORD", r#"unwrap_or("postgres".into())"#),
        format!(
            "if cfg!(debug_assertions) {{ {} }}",
            read("JWT_SECRET", literal)
        ),
        format!(
            "#[cfg(debug_assertions)] let secret = {}",
            read("JWT_SECRET", literal)
        ),
    ] {
        assert!(secret_fallbacks(&quiet)?.is_empty(), "{quiet}");
    }
    let release = format!(
        "if cfg!(debug_assertions) {{}} else {{ {} }}",
        read("JWT_SECRET", literal)
    );
    assert_eq!(secret_fallbacks(&release)?.len(), 1);
    Ok(())
}

#[test]
fn debug_only_items_keep_their_defaults() -> syn::Result<()> {
    let rule = metadata(env_secret_fallback::spec("SEC1"));
    let field = r#"#[arg(env = "JWT_SECRET", default_value = "hunter2")] secret: String"#;
    let read = r#"env::var("JWT_SECRET").unwrap_or("hunter2".into())"#;
    for (case, template) in [
        ("struct", format!("CFG struct Args {{ {field} }}")),
        ("field", format!("struct Args {{ CFG {field} }}")),
        ("variant", format!("enum Args {{ CFG Run {{ {field} }} }}")),
        (
            "method",
            format!("impl Args {{ CFG fn secret() -> String {{ {read} }} }}"),
        ),
        (
            "static",
            format!("CFG static SECRET: Lazy<String> = Lazy::new(|| {read});"),
        ),
        (
            "arm",
            format!("fn load() {{ match mode {{ CFG Mode::A => {read}, _ => fail() }} }}"),
        ),
    ] {
        for (cfg, expected) in [
            ("", 1),
            ("#[cfg(debug_assertions)]", 0),
            ("#[cfg(all(debug_assertions, unix))]", 0),
            ("#[cfg(any(test, debug_assertions))]", 0),
            ("#[cfg(not(debug_assertions))]", 1),
            ("#[cfg(any(debug_assertions, unix))]", 1),
        ] {
            let text = template.replace("CFG", cfg);
            let found = env_secret_fallback::check(&rule, source(&text), &syn::parse_file(&text)?);
            assert_eq!(found.len(), expected, "{case} {cfg}");
        }
    }
    Ok(())
}
