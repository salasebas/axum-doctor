use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};
use crate::{SourceSpan, Suppression, SuppressionConfig};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Suppression missing reason",
        category: Category::Project,
        severity: Severity::Info,
        confidence: Confidence::High,
        tags: &["project", "suppressions"],
        explanation: "Reports inline suppression directives that omit the configured reason field.",
        remediation: "Add reason=\"...\" to each suppression directive that is meant to remain.",
    }
}

#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    config: &SuppressionConfig,
    suppressions: &[Suppression],
) -> Vec<Diagnostic> {
    if !config.require_reason {
        return Vec::new();
    }
    suppressions
        .iter()
        .filter(|suppression| suppression.reason.is_none())
        .map(|suppression| {
            metadata
                .diagnostic_builder()
                .span(SourceSpan::new(
                    suppression.file.clone(),
                    suppression.start_line,
                    1,
                ))
                .message(format!(
                    "Suppression for {} is missing a reason.",
                    suppression.rule_id
                ))
                .evidence("suppression", format!("ignore {}", suppression.rule_id))
                .help("Add `reason=\"...\"` to explain why the suppression is intentional.")
                .fingerprint(format!(
                    "{}:{}:{}",
                    metadata.id, suppression.file, suppression.start_line
                ))
                .build()
        })
        .collect()
}
