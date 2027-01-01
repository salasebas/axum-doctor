use std::fs;

use camino::Utf8Path;
use web_doctor_core::rust_rules::docker_debug_build;

use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::workspace_file_scan_rule;

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![workspace_file_scan_rule(
        docker_debug_build::spec("AXD11003"),
        check_docker_debug_build,
    )
    .opt_in()]
}

fn check_docker_debug_build(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    let path = Utf8Path::new("Dockerfile");
    let Ok(text) = fs::read_to_string(context.project.workspace.root.join(path)) else {
        return Vec::new();
    };
    docker_debug_build::check(metadata, path, &text)
}
