use std::fs;

use crate::model::{Diagnostic, SourceSpan};
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::base;

pub(super) fn check_docker_latest(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    dockerfile_lines(context)
        .into_iter()
        .filter(|(_, line)| line.trim_start().starts_with("FROM ") && line.contains(":latest"))
        .map(|(line_number, line)| {
            base(metadata)
                .span(SourceSpan::new("Dockerfile", line_number, 1))
                .message("Dockerfile base image uses the `latest` tag.")
                .evidence("dockerfile", line.trim())
                .help("Pin base images to a specific version or digest for reproducible builds.")
                .fingerprint(format!("AXD11002:Dockerfile:{line_number}"))
                .build()
        })
        .collect()
}

pub(super) fn check_docker_debug_build(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    dockerfile_lines(context)
        .into_iter()
        .filter(|(_, line)| line.contains("cargo build") && !line.contains("--release"))
        .map(|(line_number, line)| {
            base(metadata)
                .span(SourceSpan::new("Dockerfile", line_number, 1))
                .message("Dockerfile appears to run a debug cargo build.")
                .evidence("dockerfile", line.trim())
                .help("Use `cargo build --release` or another optimized production build path.")
                .fingerprint(format!("AXD11003:Dockerfile:{line_number}"))
                .build()
        })
        .collect()
}

fn dockerfile_lines(context: &RuleContext<'_>) -> Vec<(usize, String)> {
    let path = context.project.workspace.root.join("Dockerfile");
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.to_string()))
        .collect()
}
