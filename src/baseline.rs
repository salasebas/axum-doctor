use std::collections::BTreeSet;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8Path;

use crate::model::{Baseline, BaselineItem, Diagnostic, Summary, Suppression};
use crate::{DoctorError, DoctorResult};

/// Apply inline suppressions to diagnostics and return visible diagnostics plus the count suppressed.
#[must_use]
pub fn apply_suppressions(
    diagnostics: Vec<Diagnostic>,
    suppressions: &mut [Suppression],
    require_reason: bool,
) -> (Vec<Diagnostic>, usize) {
    let mut visible = Vec::new();
    let mut suppressed = 0;

    for diagnostic in diagnostics {
        if let Some(suppression) = suppressions.iter_mut().find(|suppression| {
            suppression.matches(&diagnostic) && (!require_reason || suppression.reason.is_some())
        }) {
            suppression.used = true;
            suppressed += 1;
        } else {
            visible.push(diagnostic);
        }
    }

    (visible, suppressed)
}

/// Apply a baseline file to diagnostics and return visible diagnostics plus ignored count.
pub fn apply_baseline(
    diagnostics: Vec<Diagnostic>,
    baseline_path: Option<&Utf8Path>,
) -> DoctorResult<(Vec<Diagnostic>, usize)> {
    let Some(path) = baseline_path else {
        return Ok((diagnostics, 0));
    };
    if !path.exists() {
        return Err(DoctorError::Config {
            message: format!("baseline `{path}` does not exist"),
            source: None,
        });
    }

    let baseline = read_baseline(path)?;
    let fingerprints = baseline
        .items
        .iter()
        .map(|item| item.fingerprint.as_str())
        .collect::<BTreeSet<_>>();
    let mut ignored = 0;
    let visible = diagnostics
        .into_iter()
        .filter(|diagnostic| {
            if fingerprints.contains(diagnostic.fingerprint.as_str()) {
                ignored += 1;
                false
            } else {
                true
            }
        })
        .collect();
    Ok((visible, ignored))
}

/// Read a baseline file.
pub fn read_baseline(path: &Utf8Path) -> DoctorResult<Baseline> {
    let text = fs::read_to_string(path).map_err(|source| DoctorError::Io {
        message: format!("failed to read baseline `{path}`"),
        source: source.to_string(),
    })?;
    serde_json::from_str(&text).map_err(|source| DoctorError::Config {
        message: format!("failed to parse baseline `{path}`"),
        source: Some(source.to_string()),
    })
}

/// Write a baseline file from diagnostics.
pub fn write_baseline(path: &Utf8Path, diagnostics: &[Diagnostic]) -> DoctorResult<()> {
    let baseline = Baseline {
        version: 1,
        created_at: created_at_string(),
        tool_version: crate::VERSION.to_string(),
        items: diagnostics
            .iter()
            .map(|diagnostic| BaselineItem {
                fingerprint: diagnostic.fingerprint.clone(),
                rule_id: diagnostic.id.clone(),
                reason: Some("generated baseline".to_string()),
            })
            .collect(),
    };
    let text = serde_json::to_string_pretty(&baseline).map_err(|source| DoctorError::Internal {
        message: "failed to serialize baseline".to_string(),
        source: Some(source.to_string()),
    })?;
    fs::write(path, format!("{text}\n")).map_err(|source| DoctorError::Io {
        message: format!("failed to write baseline `{path}`"),
        source: source.to_string(),
    })
}

/// Rebuild summary after filtering diagnostics.
#[must_use]
pub fn summary_with_filter_counts(
    diagnostics: &[Diagnostic],
    suppressed: usize,
    baseline_ignored: usize,
) -> Summary {
    let mut summary = Summary::from_diagnostics(diagnostics);
    summary.suppressed = suppressed;
    summary.baseline_ignored = baseline_ignored;
    summary
}

fn created_at_string() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    format!("unix:{seconds}")
}
