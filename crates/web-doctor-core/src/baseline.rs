use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::Diagnostic;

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
    /// Count entries that no longer match any diagnostic.
    #[must_use]
    pub fn stale_count(&self, diagnostics: &[Diagnostic]) -> usize {
        let current = fingerprints(diagnostics);
        self.items
            .iter()
            .filter(|item| !current.contains(item.fingerprint.as_str()))
            .count()
    }

    /// Keep matching entries in their original order and return the number removed.
    pub fn prune(&mut self, diagnostics: &[Diagnostic]) -> usize {
        let current = fingerprints(diagnostics);
        let before = self.items.len();
        self.items
            .retain(|item| current.contains(item.fingerprint.as_str()));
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

fn fingerprints(diagnostics: &[Diagnostic]) -> BTreeSet<&str> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.fingerprint.as_str())
        .collect()
}
