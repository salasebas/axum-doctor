use semver::Version;

use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{base, dependency_graph_rule, RuleSpec};

pub(super) fn rules() -> Vec<RuleDefinition> {
    vec![dependency_graph_rule(
        RuleSpec {
            id: "AXD12001",
            title: "Duplicate core runtime crates",
            category: Category::DependencyHygiene,
            severity: Severity::Warn,
            confidence: Confidence::High,
            tags: &["dependencies"],
            explanation: "Reports duplicate core runtime crates that can indicate dependency hygiene issues.",
            remediation: "Align runtime crate versions or remove duplicate direct dependencies where possible.",
        },
        check_duplicate_runtime_crates,
    )]
}

pub(super) fn check_duplicate_runtime_crates(
    context: &RuleContext<'_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let core_crates = [
        "axum",
        "tower",
        "tower-http",
        "tokio",
        "hyper",
        "http",
        "http-body",
        "bytes",
        "tracing",
        "serde",
        "sqlx",
        "reqwest",
    ];
    core_crates
        .iter()
        .filter_map(|crate_name| {
            let versions = context.project.dependencies.versions_for(crate_name)?;
            let majors = versions
                .iter()
                .filter_map(|version| Version::parse(version).ok().map(|version| version.major))
                .collect::<std::collections::BTreeSet<_>>();
            (majors.len() > 1).then(|| {
                base(metadata)
                    .message(format!(
                        "Multiple major versions of `{crate_name}` were found: {}.",
                        versions.iter().cloned().collect::<Vec<_>>().join(", ")
                    ))
                    .evidence("cargo_metadata", format!("{crate_name}: {versions:?}"))
                    .help("Review duplicate core runtime crates. cargo-deny can enforce broader dependency policy.")
                    .fingerprint(format!("AXD12001:{crate_name}:multiple-majors"))
                    .build()
            })
        })
        .collect()
}
