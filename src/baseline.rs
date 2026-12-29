use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8Path;

use crate::model::{Baseline, BaselineItem, Diagnostic};
use crate::{DoctorError, DoctorResult};

/// Read a baseline file.
pub fn read_baseline(path: &Utf8Path) -> DoctorResult<Baseline> {
    if !path.exists() {
        return Err(DoctorError::Config {
            message: format!("baseline `{path}` does not exist"),
            source: None,
        });
    }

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
    write_baseline_file(path, &baseline)
}

pub(crate) fn write_baseline_file(path: &Utf8Path, baseline: &Baseline) -> DoctorResult<()> {
    let text = serde_json::to_string_pretty(baseline).map_err(|source| DoctorError::Internal {
        message: "failed to serialize baseline".to_string(),
        source: Some(source.to_string()),
    })?;
    fs::write(path, format!("{text}\n")).map_err(|source| DoctorError::Io {
        message: format!("failed to write baseline `{path}`"),
        source: source.to_string(),
    })
}

fn created_at_string() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    format!("unix:{seconds}")
}
