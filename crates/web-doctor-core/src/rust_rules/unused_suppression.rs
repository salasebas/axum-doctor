use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};
use crate::{SourceSpan, Suppression};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Unused suppression",
        category: Category::Project,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["project", "suppressions"],
        explanation: "Reports inline suppression directives that did not match any diagnostic in the current run.",
        remediation: "Remove stale suppressions or update them to match a current diagnostic intentionally.",
    }
}

/// Call after filtering, once for each unmatched directive.
#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, suppression: &Suppression) -> Diagnostic {
    metadata
        .diagnostic_builder()
        .span(SourceSpan::new(
            suppression.file.clone(),
            suppression.start_line,
            1,
        ))
        .message(format!(
            "Suppression for {} did not match any diagnostic.",
            suppression.rule_id
        ))
        .evidence(
            "suppression",
            format!("unused ignore {}", suppression.rule_id),
        )
        .help("Remove stale suppressions so future findings are not hidden accidentally.")
        .build()
}
