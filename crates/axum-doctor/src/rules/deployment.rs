use std::fs;

use camino::Utf8Path;
use web_doctor_core::rust_rules::{docker_debug_build, docker_latest};

use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::workspace_file_scan_rule;

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        workspace_file_scan_rule(docker_latest::spec("AXD11002"), check_docker_latest).opt_in(),
        workspace_file_scan_rule(
            docker_debug_build::spec("AXD11003"),
            check_docker_debug_build,
        ),
    ]
}

pub(super) fn check_docker_latest(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    check_dockerfile(context, metadata, docker_latest::check)
}

pub(super) fn check_docker_debug_build(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    check_dockerfile(context, metadata, docker_debug_build::check)
}

fn check_dockerfile(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
    check: fn(&RuleMetadata, &Utf8Path, &str) -> Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    let path = Utf8Path::new("Dockerfile");
    let Ok(text) = fs::read_to_string(context.project.workspace.root.join(path)) else {
        return Vec::new();
    };
    check(metadata, path, &text)
}
