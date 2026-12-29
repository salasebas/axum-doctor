use std::fs;
use web_doctor_core::rust_rules::{docker_debug_build, docker_latest};

use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::workspace_file_scan_rule;

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![
        workspace_file_scan_rule(docker_latest::spec("AXD11002"), check_docker_latest),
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
    dockerfile(context).map_or_else(Vec::new, |text| docker_latest::check(metadata, &text))
}

pub(super) fn check_docker_debug_build(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    dockerfile(context).map_or_else(Vec::new, |text| docker_debug_build::check(metadata, &text))
}

fn dockerfile(context: &RuleContext<'_>) -> Option<String> {
    fs::read_to_string(context.project.workspace.root.join("Dockerfile")).ok()
}
