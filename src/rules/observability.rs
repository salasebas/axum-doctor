use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::{base, find_lines, route_count, selected_axum_packages, source_contains_any};

pub(super) fn check_missing_tracing_subscriber(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    selected_axum_packages(context.project)
        .filter(|package| route_count(context, &package.name) > 0)
        .filter(|package| {
            !source_contains_any(
                context,
                &package.name,
                &[
                    "tracing_subscriber::fmt::init",
                    "tracing_subscriber::registry",
                    ".with_env_filter",
                    ".init()",
                ],
            )
        })
        .map(|package| {
            base(metadata)
                .package(package.name.clone())
                .message("No tracing subscriber initialization was detected.")
                .evidence("source", "missing tracing_subscriber init")
                .help("Initialize tracing_subscriber in the binary before serving requests.")
                .fingerprint(format!(
                    "AXD4001:{}:missing-tracing-subscriber",
                    package.name
                ))
                .build()
        })
        .collect()
}

pub(super) fn check_debug_prints(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    find_lines(context, |line| {
        line.contains("println!(") || line.contains("eprintln!(") || line.contains("dbg!(")
    })
    .into_iter()
    .filter(|(file, _, _)| !file.relative_path.as_str().contains("/tests/"))
    .map(|(file, line, text)| {
        base(metadata)
            .package(file.package.clone())
            .span(file.span_at(line, 1))
            .message("Debug-style printing was found in application source.")
            .evidence("source", text.trim())
            .help("Use tracing macros so logs carry structured fields and respect runtime filters.")
            .fingerprint(format!(
                "AXD4003:{}:{}:{line}",
                file.package, file.relative_path
            ))
            .build()
    })
    .collect()
}
