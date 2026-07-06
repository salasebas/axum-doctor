use semver::Version;

use crate::model::Diagnostic;
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::base;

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
