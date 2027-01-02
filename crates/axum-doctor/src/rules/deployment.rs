use std::collections::BTreeSet;
use std::fs;

use toml::de::DeTable;

use crate::model::{
    Category, Confidence, Diagnostic, ProjectSnapshot, Severity, SourceSpan, SourceTarget,
    WorkspaceInfo,
};
use crate::route_index::serve_calls;
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{base, workspace_rule, RuleSpec};

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        workspace_rule(
            RuleSpec {
                id: "AXD11004",
                title: "Release profile aborts on panic",
                category: Category::Deployment,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["deployment", "panic"],
                explanation: "With `panic = \"abort\"`, a panic in one request stops the server and every other request in progress.",
                remediation: "Remove `panic = \"abort\"` from `[profile.release]`. If another binary needs it, set it in a custom profile for that binary.",
            },
            check_panic_abort,
        )
        .opt_in(),
    ]
}

fn check_panic_abort(context: &RuleContext<'_, '_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    let workspace = &context.project.workspace;
    let Ok(text) = fs::read_to_string(&workspace.manifest_path) else {
        return Vec::new();
    };
    let Some(line) = release_panic_abort(&text) else {
        return Vec::new();
    };
    if !ships_axum_server(context.project) {
        return Vec::new();
    }
    vec![base(metadata)
        .span(SourceSpan::new("Cargo.toml", line, 1))
        .message("The release profile aborts on panic, so one panicking request stops the server.")
        .help(metadata.remediation)
        .evidence("cargo_profile", "profile.release.panic = \"abort\"")
        .fingerprint("AXD11004:workspace:release-panic-abort")
        .build()]
}

fn release_panic_abort(text: &str) -> Option<usize> {
    let manifest = DeTable::parse(text).ok()?;
    let panic = manifest
        .get_ref()
        .get("profile")?
        .get_ref()
        .get("release")?
        .get_ref()
        .get("panic")?;
    (panic.get_ref().as_str() == Some("abort"))
        .then(|| text[..panic.span().start].matches('\n').count() + 1)
}

fn ships_axum_server(project: &ProjectSnapshot) -> bool {
    project
        .source_index
        .production_files()
        .filter(|file| !serve_calls(file).is_empty())
        .any(|file| match &file.target {
            SourceTarget::Binary(root) => {
                project
                    .workspace
                    .package(&file.package)
                    .is_some_and(|package| {
                        package
                            .targets
                            .iter()
                            .any(|target| target.is_binary() && target.src_path == *root)
                    })
            }
            SourceTarget::Library { package, .. } => linked_by_binary(&project.workspace, package),
            SourceTarget::Detached(_) | SourceTarget::Test => false,
        })
}

fn linked_by_binary(workspace: &WorkspaceInfo, library: &str) -> bool {
    let mut linking = BTreeSet::from([library]);
    let mut pending = vec![library];
    while let Some(name) = pending.pop() {
        for package in &workspace.packages {
            let links = package.name == name
                || package
                    .direct_dependencies
                    .iter()
                    .any(|dependency| dependency == name);
            if links && package.has_binary_target() {
                return true;
            }
            if links && linking.insert(&package.name) {
                pending.push(&package.name);
            }
        }
    }
    false
}
