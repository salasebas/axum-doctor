use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Diagnostic, RuleSettings};

/// Baseline file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub version: u8,
    pub created_at: String,
    pub tool_version: String,
    pub items: Vec<BaselineItem>,
}

/// One baseline item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineItem {
    pub fingerprint: String,
    pub rule_id: String,
    pub reason: Option<String>,
}

impl Baseline {
    /// Count entries that no longer match any diagnostic. Entries for rules that are off never
    /// count, because the scan did not look for them.
    #[must_use]
    pub fn stale_count(&self, diagnostics: &[Diagnostic], rules: &RuleSettings<'_>) -> usize {
        let current = fingerprints(diagnostics);
        self.items
            .iter()
            .filter(|item| item.is_stale(&current, rules))
            .count()
    }

    /// Remove stale entries, keep the rest in order and return the number removed.
    pub fn prune(&mut self, diagnostics: &[Diagnostic], rules: &RuleSettings<'_>) -> usize {
        let current = fingerprints(diagnostics);
        let before = self.items.len();
        self.items.retain(|item| !item.is_stale(&current, rules));
        before - self.items.len()
    }

    pub(crate) fn filter(&self, diagnostics: &mut Vec<Diagnostic>) {
        let ignored = self
            .items
            .iter()
            .map(|item| item.fingerprint.as_str())
            .collect::<BTreeSet<_>>();
        diagnostics.retain(|diagnostic| !ignored.contains(diagnostic.fingerprint.as_str()));
    }
}

impl BaselineItem {
    fn is_stale(&self, current: &BTreeSet<&str>, rules: &RuleSettings<'_>) -> bool {
        rules.is_enabled(&self.rule_id) && !current.contains(self.fingerprint.as_str())
    }
}

fn fingerprints(diagnostics: &[Diagnostic]) -> BTreeSet<&str> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.fingerprint.as_str())
        .collect()
}
