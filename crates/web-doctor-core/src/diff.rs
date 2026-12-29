use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};

use crate::{Diagnostic, DiffMetadata, DoctorReport, SourceRange, Tool};

/// Base report identities and the optional file or line scope of a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntroducedOnlyComparison {
    pub base_fingerprints: BTreeSet<String>,
    pub base_diagnostic_count: usize,
    pub base: Option<String>,
    pub head: Option<String>,
    pub changed_files: Vec<Utf8PathBuf>,
    pub changed_ranges: Vec<SourceRange>,
}

/// Exclude base fingerprints, then keep findings in the changed scope.
/// When `bypass_scope` returns true, a new finding survives file and range filters.
#[must_use]
pub fn apply_introduced_only<T: Tool>(
    mut report: DoctorReport<T>,
    comparison: IntroducedOnlyComparison,
    bypass_scope: impl Fn(&Diagnostic) -> bool,
) -> DoctorReport<T> {
    let current_diagnostic_count = report.diagnostics.len();
    let has_changed_scope =
        !comparison.changed_files.is_empty() || !comparison.changed_ranges.is_empty();
    let mut unchanged_diagnostic_count = 0;
    let mut scoped_out_diagnostic_count = 0;
    let mut introduced = Vec::new();

    for diagnostic in std::mem::take(&mut report.diagnostics) {
        if comparison
            .base_fingerprints
            .contains(diagnostic.fingerprint.as_str())
        {
            unchanged_diagnostic_count += 1;
            continue;
        }

        if has_changed_scope
            && !bypass_scope(&diagnostic)
            && !diagnostic_matches_changed_scope(
                &diagnostic,
                &comparison.changed_files,
                &comparison.changed_ranges,
                &report.workspace_root,
            )
        {
            scoped_out_diagnostic_count += 1;
            continue;
        }

        introduced.push(diagnostic);
    }

    let introduced_diagnostic_count = introduced.len();
    report.replace_diagnostics(introduced);
    report.mark_introduced_only(DiffMetadata {
        base: comparison.base,
        head: comparison.head,
        changed_files: comparison.changed_files,
        changed_ranges: comparison.changed_ranges,
        base_diagnostic_count: comparison.base_diagnostic_count,
        current_diagnostic_count,
        introduced_diagnostic_count,
        unchanged_diagnostic_count,
        scoped_out_diagnostic_count,
    });
    report
}

fn diagnostic_matches_changed_scope(
    diagnostic: &Diagnostic,
    changed_files: &[Utf8PathBuf],
    changed_ranges: &[SourceRange],
    workspace_root: &Utf8Path,
) -> bool {
    diagnostic_matches_changed_file(diagnostic, changed_files, workspace_root)
        || diagnostic_matches_changed_range(diagnostic, changed_ranges, workspace_root)
}

fn diagnostic_matches_changed_file(
    diagnostic: &Diagnostic,
    changed_files: &[Utf8PathBuf],
    workspace_root: &Utf8Path,
) -> bool {
    let Some(file) = diagnostic_file_for_scope(diagnostic) else {
        return false;
    };
    let diagnostic_file = normalized_scope_path(file, workspace_root);
    changed_files
        .iter()
        .any(|changed_file| normalized_scope_path(changed_file, workspace_root) == diagnostic_file)
}

pub(crate) fn diagnostic_matches_changed_range(
    diagnostic: &Diagnostic,
    changed_ranges: &[SourceRange],
    workspace_root: &Utf8Path,
) -> bool {
    let Some(range) = diagnostic_range_for_scope(diagnostic) else {
        return false;
    };
    let diagnostic_file = normalized_scope_path(&range.file, workspace_root);
    changed_ranges.iter().any(|changed_range| {
        normalized_scope_path(&changed_range.file, workspace_root) == diagnostic_file
            && lines_overlap(
                range.start.line,
                range.end.line,
                changed_range.start.line,
                changed_range.end.line,
            )
    })
}

fn diagnostic_file_for_scope(diagnostic: &Diagnostic) -> Option<&Utf8Path> {
    diagnostic
        .range
        .as_ref()
        .map(|range| range.file.as_path())
        .or_else(|| diagnostic.span.as_ref().map(|span| span.file.as_path()))
}

fn diagnostic_range_for_scope(diagnostic: &Diagnostic) -> Option<SourceRange> {
    diagnostic
        .range
        .clone()
        .or_else(|| diagnostic.span.as_ref().map(|span| span.point_range(None)))
}

fn lines_overlap(left_start: usize, left_end: usize, right_start: usize, right_end: usize) -> bool {
    left_start <= right_end && right_start <= left_end
}

fn normalized_scope_path(path: &Utf8Path, workspace_root: &Utf8Path) -> String {
    let relative = if path.is_absolute() {
        path.strip_prefix(workspace_root).unwrap_or(path)
    } else {
        path
    };
    relative
        .as_str()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}
