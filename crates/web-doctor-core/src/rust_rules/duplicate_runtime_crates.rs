use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};
use semver::Version;
use std::collections::BTreeSet;

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Duplicate core runtime crates",
        category: Category::DependencyHygiene,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["dependencies"],
        explanation:
            "Reports duplicate core runtime crates that can indicate dependency hygiene issues.",
        remediation:
            "Align runtime crate versions or remove duplicate direct dependencies where possible.",
    }
}

#[must_use]
pub fn check<'a, M>(
    metadata: &RuleMetadata<M>,
    dependencies: impl IntoIterator<Item = (&'a str, &'a BTreeSet<String>)>,
) -> Vec<Diagnostic> {
    dependencies
        .into_iter()
        .filter_map(|(crate_name, versions)| {
            let majors = versions
                .iter()
                .filter_map(|version| Version::parse(version).ok().map(|version| version.major))
                .collect::<BTreeSet<_>>();
            (majors.len() > 1).then(|| {
                metadata
                    .diagnostic_builder()
                    .message(format!(
                        "Multiple major versions of `{crate_name}` were found: {}.",
                        versions.iter().cloned().collect::<Vec<_>>().join(", ")
                    ))
                    .evidence("cargo_metadata", format!("{crate_name}: {versions:?}"))
                    .help("Review duplicate core runtime crates. cargo-deny can enforce broader dependency policy.")
                    .fingerprint(format!("{}:{crate_name}:multiple-majors", metadata.id))
                    .build()
            })
        })
        .collect()
}
