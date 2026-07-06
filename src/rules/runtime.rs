use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::{
    base, find_lines, selected_axum_packages, source_contains, source_contains_any,
};

pub(super) fn check_missing_tokio_runtime(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| package.has_binary_target())
        .filter(|package| {
            source_contains(context, &package.name, "axum::serve")
                && !source_contains_any(context, &package.name, &["#[tokio::main]", "tokio::runtime"])
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("The package calls axum::serve, but no Tokio runtime marker was found.")
                .evidence("source", "axum::serve without #[tokio::main] or tokio::runtime")
                .help("Initialize a Tokio runtime, usually with `#[tokio::main]` on the binary entry point.")
                .fingerprint(format!("AXD1001:{}:missing-tokio-runtime", package.name))
                .build()
        })
        .collect()
}

pub(super) fn check_missing_graceful_shutdown(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    find_lines(context, |line| line.contains("axum::serve"))
        .into_iter()
        .filter(|(file, _, _)| !file.text.contains("with_graceful_shutdown"))
        .map(|(file, line, text)| {
            base(metadata)
                .package(file.package.clone())
                .span(file.span_at(line, 1))
                .message("axum::serve is used without `.with_graceful_shutdown(...)`.")
                .evidence("source_call", text.trim())
                .help("Add a shutdown future that handles Ctrl+C and SIGTERM before awaiting the server.")
                .fingerprint(format!("AXD1003:{}:{}:serve", file.package, file.relative_path))
                .build()
        })
        .collect()
}

pub(super) fn check_hardcoded_bind(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    find_lines(context, |line| {
        line.contains("TcpListener::bind(\"0.0.0.0:")
            || line.contains("TcpListener::bind(\"127.0.0.1:")
            || line.contains("SocketAddr::from(([0, 0, 0, 0],")
            || line.contains("SocketAddr::from(([127, 0, 0, 1],")
    })
    .into_iter()
    .map(|(file, line, text)| {
        base(metadata)
            .package(file.package.clone())
            .span(file.span_at(line, 1))
            .message("The server bind address or port appears to be hardcoded.")
            .evidence("source", text.trim())
            .help("Load bind host/port from typed configuration or environment at startup.")
            .fingerprint(format!(
                "AXD1004:{}:{}:{line}",
                file.package, file.relative_path
            ))
            .build()
    })
    .collect()
}
