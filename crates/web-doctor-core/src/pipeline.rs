use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use crate::diff::diagnostic_matches_changed_range;
use crate::{
    Baseline, Confidence, Diagnostic, RuleSettings, SourceRange, Summary, SuppressionConfig,
};

/// Inline suppression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suppression {
    pub rule_id: String,
    pub file: Utf8PathBuf,
    pub start_line: usize,
    pub end_line: usize,
    pub reason: Option<String>,
    pub used: bool,
}

impl Suppression {
    fn lines(&self) -> RangeInclusive<usize> {
        self.start_line..=self.end_line
    }

    #[must_use]
    pub fn matches(&self, diagnostic: &Diagnostic) -> bool {
        diagnostic.id == self.rule_id
            && diagnostic
                .span
                .as_ref()
                .is_some_and(|span| span.file == self.file && self.lines().contains(&span.line))
    }
}

/// Overrides and filters resolved by the calling framework.
#[derive(Debug)]
pub struct DiagnosticPolicy<'a> {
    pub rules: &'a RuleSettings<'a>,
    pub include_low_confidence: bool,
    pub suppression: &'a SuppressionConfig,
    pub baseline: Option<&'a Baseline>,
    /// Edited lines of the scanned source. Leave empty when the change is unknown.
    pub changed_ranges: &'a [SourceRange],
    /// Directory that relative paths in `changed_ranges` start from.
    pub workspace_root: &'a Utf8Path,
}

#[derive(Debug)]
pub struct ProcessedDiagnostics {
    pub diagnostics: Vec<Diagnostic>,
    pub summary: Summary,
}

impl DiagnosticPolicy<'_> {
    /// Apply overrides before computing identity, then suppress, filter, and sort findings.
    /// The framework decides whether an unused directive should produce a diagnostic. It is not
    /// asked about directives for rules that are off.
    ///
    /// `fingerprint` may return the same value for identical findings at different locations.
    /// The first keeps that value and later ones get an `:occurrence-N` suffix. Findings outside
    /// `changed_ranges` come first, then source order decides. Suppressed findings kept by
    /// `show_suppressions` get a `:suppressed` suffix and are numbered separately.
    #[must_use]
    pub fn process(
        &self,
        raw: Vec<Diagnostic>,
        suppressions: &mut [Suppression],
        fingerprint: impl Fn(&Diagnostic) -> String,
        unused: impl Fn(&Suppression) -> Option<Diagnostic>,
    ) -> ProcessedDiagnostics {
        let apply_policy = |mut diagnostic: Diagnostic| {
            if !self.rules.is_enabled(&diagnostic.id) {
                return None;
            }
            if let Some(rule) = self.rules.get(&diagnostic.id) {
                diagnostic.severity = rule.severity_or(diagnostic.severity);
                diagnostic.confidence = rule.confidence_or(diagnostic.confidence);
            }
            if !self.include_low_confidence && diagnostic.confidence == Confidence::Low {
                return None;
            }
            diagnostic.fingerprint = fingerprint(&diagnostic);
            Some(diagnostic)
        };

        let diagnostics = dedupe_diagnostics(raw.into_iter().filter_map(apply_policy));
        let (mut diagnostics, suppressed) =
            apply_suppressions(diagnostics, suppressions, self.suppression);
        let suppressed_count = suppressed.len();
        diagnostics.extend(
            suppressions
                .iter()
                .filter(|suppression| !suppression.used)
                .filter(|suppression| self.rules.is_enabled(&suppression.rule_id))
                .filter(|suppression| {
                    !self.suppression.require_reason || suppression.reason.is_some()
                })
                .filter_map(unused)
                .filter_map(apply_policy),
        );
        if self.suppression.show_suppressions {
            diagnostics.extend(suppressed.into_iter().map(|mut diagnostic| {
                diagnostic.fingerprint.push_str(":suppressed");
                diagnostic
            }));
        }
        self.sort_unchanged_first(&mut diagnostics);
        number_occurrences(&mut diagnostics);

        let before_baseline = diagnostics.len();
        let mut stale = 0;
        if let Some(baseline) = self.baseline {
            stale = baseline.stale_count(&diagnostics, self.rules);
            baseline.filter(&mut diagnostics);
        }
        sort_diagnostics(&mut diagnostics);
        let mut summary = Summary::from_diagnostics(&diagnostics);
        summary.suppressed = suppressed_count;
        summary.baseline_ignored = before_baseline - diagnostics.len();
        summary.baseline_stale = stale;
        ProcessedDiagnostics {
            diagnostics,
            summary,
        }
    }

    fn sort_unchanged_first(&self, diagnostics: &mut [Diagnostic]) {
        diagnostics.sort_by_cached_key(|diagnostic| {
            (
                diagnostic_matches_changed_range(
                    diagnostic,
                    self.changed_ranges,
                    self.workspace_root,
                ),
                diagnostic_line(diagnostic),
                diagnostic_column(diagnostic),
            )
        });
    }
}

fn number_occurrences(diagnostics: &mut [Diagnostic]) {
    let mut occurrences = BTreeMap::<String, usize>::new();
    for diagnostic in diagnostics {
        let occurrence = occurrences
            .entry(diagnostic.fingerprint.clone())
            .and_modify(|count| *count += 1)
            .or_insert(1);
        if *occurrence > 1 {
            diagnostic
                .fingerprint
                .push_str(&format!(":occurrence-{occurrence}"));
        }
    }
}

fn sort_diagnostics(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by(|left, right| {
        diagnostic_file(left)
            .cmp(diagnostic_file(right))
            .then_with(|| diagnostic_line(left).cmp(&diagnostic_line(right)))
            .then_with(|| diagnostic_column(left).cmp(&diagnostic_column(right)))
            .then_with(|| left.id.cmp(&right.id))
            .then_with(|| left.fingerprint.cmp(&right.fingerprint))
    });
}

fn diagnostic_file(diagnostic: &Diagnostic) -> &Utf8Path {
    diagnostic
        .span
        .as_ref()
        .map(|span| span.file.as_path())
        .unwrap_or_else(|| Utf8Path::new(""))
}

fn diagnostic_line(diagnostic: &Diagnostic) -> usize {
    diagnostic.span.as_ref().map_or(0, |span| span.line)
}

fn diagnostic_column(diagnostic: &Diagnostic) -> usize {
    diagnostic.span.as_ref().map_or(0, |span| span.column)
}

fn dedupe_diagnostics(diagnostics: impl Iterator<Item = Diagnostic>) -> Vec<Diagnostic> {
    let mut by_fingerprint_and_span: BTreeMap<DiagnosticDedupKey, Diagnostic> = BTreeMap::new();
    for diagnostic in diagnostics {
        by_fingerprint_and_span
            .entry(DiagnosticDedupKey::from(&diagnostic))
            .and_modify(|existing| merge_diagnostic_evidence(existing, &diagnostic))
            .or_insert(diagnostic);
    }
    by_fingerprint_and_span.into_values().collect()
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct DiagnosticDedupKey {
    fingerprint: String,
    span: Option<(Utf8PathBuf, usize, usize)>,
}

impl From<&Diagnostic> for DiagnosticDedupKey {
    fn from(diagnostic: &Diagnostic) -> Self {
        Self {
            fingerprint: diagnostic.fingerprint.clone(),
            span: diagnostic
                .span
                .as_ref()
                .map(|span| (span.file.clone(), span.line, span.column)),
        }
    }
}

fn merge_diagnostic_evidence(existing: &mut Diagnostic, diagnostic: &Diagnostic) {
    for evidence in &diagnostic.evidence {
        if !existing.evidence.contains(evidence) {
            existing.evidence.push(evidence.clone());
        }
    }
}

fn apply_suppressions(
    diagnostics: Vec<Diagnostic>,
    suppressions: &mut [Suppression],
    config: &SuppressionConfig,
) -> (Vec<Diagnostic>, Vec<Diagnostic>) {
    if suppressions.is_empty() {
        return (diagnostics, Vec::new());
    }

    let mut by_rule_and_file = HashMap::<_, Vec<_>>::new();
    for suppression in suppressions {
        suppression.used = false;
        if !config.require_reason || suppression.reason.is_some() {
            let key = (suppression.rule_id.as_str(), suppression.file.as_path());
            by_rule_and_file
                .entry(key)
                .or_default()
                .push((suppression.lines(), Cell::from_mut(&mut suppression.used)));
        }
    }
    let mut visible = Vec::new();
    let mut suppressed = Vec::new();

    for diagnostic in diagnostics {
        let matched = diagnostic.span.as_ref().and_then(|span| {
            let key = (diagnostic.id.as_str(), span.file.as_path());
            by_rule_and_file
                .get(&key)?
                .iter()
                .find(|(lines, _)| lines.contains(&span.line))
        });
        if let Some((_, used)) = matched {
            used.set(true);
            suppressed.push(diagnostic);
        } else {
            visible.push(diagnostic);
        }
    }

    (visible, suppressed)
}
