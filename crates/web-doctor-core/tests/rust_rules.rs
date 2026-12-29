#![cfg(feature = "rust-rules")]

use std::collections::BTreeSet;

use camino::Utf8Path;
use web_doctor_core::rust_rules::{
    debug_prints, docker_debug_build, docker_latest, duplicate_runtime_crates, hardcoded_bind,
    hardcoded_secret,
    missing_lockfile::{self, Lockfile},
    missing_tracing_subscriber, reqwest_client_without_timeout, suppression_missing_reason,
    unused_suppression, workspace_resolver, Function, HandlerRule, Source,
};
use web_doctor_core::{RuleMetadata, RuleMetadataSpec, SourceSpan, Suppression, SuppressionConfig};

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

fn function(body: &str) -> Function<'_> {
    Function {
        package: "server",
        path: Utf8Path::new("src/api.rs"),
        name: "query",
        start_line: 12,
        body,
    }
}

#[test]
fn source_checks_use_the_callers_ids_paths_and_in_memory_text() {
    let debug = metadata(debug_prints::spec("APP01"));
    let file = source("fn run() {\n    dbg!(value);\n}");
    let findings = debug_prints::check(&debug, file);
    assert_eq!(findings.len(), 1);
    let diagnostic = &findings[0];
    assert_eq!(diagnostic.id, "APP01");
    assert_eq!(diagnostic.span, Some(SourceSpan::new(file.path, 2, 1)));
    assert_eq!(diagnostic.fingerprint, "APP01:server:src/main.rs:2");
    assert_eq!(
        diagnostic.docs_url.as_deref(),
        Some("https://example.org/server/docs/rules/APP01.md")
    );
    assert!(debug_prints::check(
        &debug,
        Source {
            path: Utf8Path::new("server/tests/api.rs"),
            ..file
        }
    )
    .is_empty());

    let bind = metadata(hardcoded_bind::spec("APP02"));
    assert_eq!(
        hardcoded_bind::check(&bind, source(r#"TcpListener::bind("127.0.0.1:9000")"#)).len(),
        1
    );
    assert!(hardcoded_bind::check(&bind, source("TcpListener::bind(settings.address)")).is_empty());
}

#[test]
fn secret_diagnostics_preserve_source_lines_and_redact_values(
) -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(hardcoded_secret::spec("APP03"));
    let file = source("fn main() {\n    let password = \"sentinel-value\";\n}");
    let findings = hardcoded_secret::check(&rule, file);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].span, Some(SourceSpan::new(file.path, 2, 1)));
    let json = serde_json::to_string(&findings)?;
    assert!(json.contains("APP03 hardcoded secret-like value"));
    assert!(!json.contains("sentinel-value"));
    Ok(())
}

#[test]
fn handlers_use_the_adapters_guidance_only_when_the_pattern_matches() {
    for (rule, body) in [
        (HandlerRule::DatabasePool, "PgPool::connect(url)"),
        (HandlerRule::HttpClient, "reqwest::Client::new()"),
        (HandlerRule::Environment, "std::env::var(key)"),
        (HandlerRule::Unwrap, "result.unwrap()"),
        (HandlerRule::Placeholder, "todo!()"),
        (HandlerRule::Panic, "panic!()"),
    ] {
        let meta = metadata(rule.spec("HANDLER"));
        let check = |body: &str| {
            rule.check(
                &meta,
                function(body),
                "Handler issue",
                "Use shared context.",
            )
        };
        assert!(check("Ok(response)").is_none());
        let finding = check(body);
        assert!(
            finding.is_some_and(|d| d.message == "Handler issue"
                && d.help == ["Use shared context."]
                && d.span == Some(SourceSpan::new("src/api.rs", 12, 1))
                && d.fingerprint
                    .starts_with("HANDLER:server:src/api.rs:query:")),
            "{rule:?}"
        );
    }
}

#[test]
fn timeouts_are_checked_on_any_function() {
    let meta = metadata(reqwest_client_without_timeout::spec("CLIENT"));
    let check = |body: &str| reqwest_client_without_timeout::check(&meta, function(body));
    assert!(check("Client::builder().build()").is_some());
    assert!(check("Client::builder().timeout(limit).build()").is_none());
}

#[test]
fn deployment_checks_distinguish_debug_and_release_images() {
    let image = metadata(docker_latest::spec("IMAGE"));
    let build = metadata(docker_debug_build::spec("BUILD"));
    let text = "FROM rust:latest\nRUN cargo build";
    let release = "FROM rust:1.91\nRUN cargo build --release";
    for file in [
        "Dockerfile",
        "services/api/Dockerfile",
        "services/web/Dockerfile",
    ] {
        let path = Utf8Path::new(file);
        let tags = docker_latest::check(&image, path, text);
        let builds = docker_debug_build::check(&build, path, text);
        assert_eq!(tags.len(), 1);
        assert_eq!(builds.len(), 1);
        assert_eq!(tags[0].span, Some(SourceSpan::new(path, 1, 1)));
        assert_eq!(builds[0].span, Some(SourceSpan::new(path, 2, 1)));
        assert_eq!(tags[0].fingerprint, format!("IMAGE:{file}:1"));
        assert_eq!(builds[0].fingerprint, format!("BUILD:{file}:2"));
        assert!(docker_latest::check(&image, path, release).is_empty());
        assert!(docker_debug_build::check(&build, path, release).is_empty());
    }
}

#[test]
fn cargo_checks_accept_application_and_dependency_facts_from_any_analyzer() {
    let lock = metadata(missing_lockfile::spec("LOCK"));
    assert_eq!(
        missing_lockfile::check(&lock, Lockfile::Missing, ["api", "worker"]).len(),
        2
    );
    assert!(missing_lockfile::check(&lock, Lockfile::Present, ["api"]).is_empty());
    let resolver = metadata(workspace_resolver::spec("RESOLVER"));
    assert_eq!(workspace_resolver::check(&resolver, None).len(), 1);
    assert!(workspace_resolver::check(&resolver, Some("3")).is_empty());
    let versions = metadata(duplicate_runtime_crates::spec("VERSIONS"));
    let mixed = BTreeSet::from(["1.0.0".into(), "2.0.0".into()]);
    let compatible = BTreeSet::from(["1.0.0".into(), "1.1.0".into()]);
    let results =
        duplicate_runtime_crates::check(&versions, [("runtime", &mixed), ("library", &compatible)]);
    assert_eq!(results.len(), 1);
    assert!(results[0].message.contains("`runtime`"));
}

#[test]
fn tracing_checks_all_sources_of_the_selected_package() {
    let meta = metadata(missing_tracing_subscriber::spec("TRACE"));
    assert!(missing_tracing_subscriber::check(&meta, "api", ["fn main() {}"]).is_some());
    assert!(missing_tracing_subscriber::check(
        &meta,
        "api",
        ["fn main() {}", "tracing_subscriber::fmt::init();"]
    )
    .is_none());
}

#[test]
fn suppression_checks_keep_the_original_rule_id_in_the_message() {
    let directives = [Suppression {
        file: "src/api.rs".into(),
        start_line: 4,
        end_line: 4,
        rule_id: "CLIENT".into(),
        reason: None,
        used: false,
    }];
    let reason = metadata(suppression_missing_reason::spec("REASON"));
    let mut config = SuppressionConfig::default();
    let findings = suppression_missing_reason::check(&reason, &config, &directives);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].message.contains("CLIENT"));
    config.require_reason = false;
    assert!(suppression_missing_reason::check(&reason, &config, &directives).is_empty());
    let unused = metadata(unused_suppression::spec("UNUSED"));
    assert!(unused_suppression::check(&unused, &directives[0])
        .message
        .contains("CLIENT"));
}
