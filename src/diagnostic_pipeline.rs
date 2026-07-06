use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::baseline::{compare_baseline, read_baseline};
use crate::config::DoctorConfig;
use crate::model::{
    BaselineItem, Category, Confidence, Diagnostic, DiffMetadata, DoctorReport, Evidence,
    ProjectSnapshot, RouteInfo, Severity, SourceFile, SourceRange, SourceSpan, Summary,
    Suppression,
};
use crate::rule::{RuleExecutionMode, RuleMetadata, RuleMetadataSpec};
use crate::DoctorResult;

pub(crate) struct DiagnosticPipelineInput<'a> {
    pub raw_diagnostics: Vec<Diagnostic>,
    pub project: &'a mut ProjectSnapshot,
    pub config: &'a DoctorConfig,
    pub baseline: BaselineData<'a>,
    pub scan: ScanContext<'a>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum BaselineData<'a> {
    Disabled,
    Path(&'a Utf8Path),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScanContext<'a> {
    pub workspace_root: &'a Utf8Path,
}

pub(crate) struct ProcessedDiagnostics {
    pub diagnostics: Vec<Diagnostic>,
    pub summary: Summary,
}

pub(crate) fn pipeline_diagnostic_metadata() -> Vec<RuleMetadata> {
    vec![unused_suppression_metadata()]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IntroducedOnlyComparison {
    pub base_fingerprints: BTreeSet<String>,
    pub base_diagnostic_count: usize,
    pub base: Option<String>,
    pub head: Option<String>,
    pub changed_files: Vec<Utf8PathBuf>,
    pub changed_ranges: Vec<SourceRange>,
}

pub(crate) fn process_diagnostics(
    input: DiagnosticPipelineInput<'_>,
) -> DoctorResult<ProcessedDiagnostics> {
    reset_suppressions(&mut input.project.source_index.suppressions);

    let diagnostics = input
        .raw_diagnostics
        .into_iter()
        .filter_map(|diagnostic| apply_policy(diagnostic, input.project, input.config, input.scan))
        .collect::<Vec<_>>();
    let diagnostics = dedupe_diagnostics(diagnostics);
    let (mut diagnostics, suppressed) = apply_suppressions(
        diagnostics,
        &mut input.project.source_index.suppressions,
        input.config.suppression.require_reason,
        input.config.suppression.show_suppressions,
    );

    let unused_suppression_diagnostics = unused_suppression_diagnostics(
        &input.project.source_index.suppressions,
        input.config.suppression.require_reason,
    )
    .into_iter()
    .filter_map(|diagnostic| apply_policy(diagnostic, input.project, input.config, input.scan));
    diagnostics.extend(unused_suppression_diagnostics);

    let baseline_result = apply_baseline(diagnostics, input.baseline)?;
    let mut diagnostics = baseline_result.diagnostics;
    sort_diagnostics(&mut diagnostics);
    let mut summary = Summary::from_diagnostics(&diagnostics);
    summary.suppressed = suppressed;
    summary.baseline_ignored = baseline_result.ignored;
    summary.baseline_stale = baseline_result.stale_items.len();

    Ok(ProcessedDiagnostics {
        diagnostics,
        summary,
    })
}

pub(crate) fn apply_introduced_only(
    mut report: DoctorReport,
    comparison: IntroducedOnlyComparison,
) -> DoctorReport {
    let current_diagnostic_count = report.diagnostics.len();
    let has_changed_scope =
        !comparison.changed_files.is_empty() || !comparison.changed_ranges.is_empty();
    let mut unchanged_diagnostic_count = 0;
    let mut scoped_out_diagnostic_count = 0;
    let mut introduced = Vec::new();

    for diagnostic in &report.diagnostics {
        if comparison
            .base_fingerprints
            .contains(diagnostic.fingerprint.as_str())
        {
            unchanged_diagnostic_count += 1;
            continue;
        }

        if has_changed_scope
            && !diagnostic_has_route_identity(diagnostic)
            && !diagnostic_matches_changed_scope(
                diagnostic,
                &comparison.changed_files,
                &comparison.changed_ranges,
                &report.workspace_root,
            )
        {
            scoped_out_diagnostic_count += 1;
            continue;
        }

        introduced.push(diagnostic.clone());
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

fn diagnostic_has_route_identity(diagnostic: &Diagnostic) -> bool {
    diagnostic
        .fingerprint
        .split(':')
        .any(|part| part.starts_with("route-"))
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

fn diagnostic_matches_changed_range(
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

fn reset_suppressions(suppressions: &mut [Suppression]) {
    for suppression in suppressions {
        suppression.used = false;
    }
}

fn apply_policy(
    mut diagnostic: Diagnostic,
    project: &ProjectSnapshot,
    config: &DoctorConfig,
    scan: ScanContext<'_>,
) -> Option<Diagnostic> {
    if !config.rule_enabled(&diagnostic.id) {
        return None;
    }

    diagnostic.severity = config.severity_for(&diagnostic.id, diagnostic.severity);
    diagnostic.confidence = config.confidence_for(&diagnostic.id, diagnostic.confidence);
    if !config.include_low_confidence && diagnostic.confidence == Confidence::Low {
        return None;
    }

    diagnostic.fingerprint = stable_fingerprint(&diagnostic, project, scan);
    Some(diagnostic)
}

fn dedupe_diagnostics(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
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
    require_reason: bool,
    show_suppressions: bool,
) -> (Vec<Diagnostic>, usize) {
    let mut visible = Vec::new();
    let mut suppressed = 0;

    for diagnostic in diagnostics {
        if let Some(suppression) = suppressions.iter_mut().find(|suppression| {
            suppression.matches(&diagnostic) && (!require_reason || suppression.reason.is_some())
        }) {
            suppression.used = true;
            suppressed += 1;
            if show_suppressions {
                visible.push(diagnostic);
            }
        } else {
            visible.push(diagnostic);
        }
    }

    (visible, suppressed)
}

fn unused_suppression_diagnostics(
    suppressions: &[Suppression],
    require_reason: bool,
) -> Vec<Diagnostic> {
    let metadata = unused_suppression_metadata();
    suppressions
        .iter()
        .filter(|suppression| !suppression.used)
        .filter(|suppression| !require_reason || suppression.reason.is_some())
        .map(|suppression| {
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
        })
        .collect()
}

fn unused_suppression_metadata() -> RuleMetadata {
    RuleMetadata::built_in(
        RuleMetadataSpec {
            id: "AXD0007",
            title: "Unused suppression",
            category: Category::Project,
            severity: Severity::Warn,
            confidence: Confidence::High,
            tags: &["project", "suppressions"],
            explanation: "Reports inline suppression directives that did not match any diagnostic in the current run.",
            remediation: "Remove stale suppressions or update them to match a current diagnostic intentionally.",
        },
        RuleExecutionMode::DiagnosticPipeline,
    )
}

fn apply_baseline(
    diagnostics: Vec<Diagnostic>,
    baseline: BaselineData<'_>,
) -> DoctorResult<BaselineApplicationResult> {
    let BaselineData::Path(path) = baseline else {
        return Ok(BaselineApplicationResult {
            diagnostics,
            ignored: 0,
            stale_items: Vec::new(),
        });
    };

    let baseline = read_baseline(path)?;
    let comparison = compare_baseline(&baseline, &diagnostics);
    let fingerprints = baseline
        .items
        .iter()
        .map(|item| item.fingerprint.as_str())
        .collect::<BTreeSet<_>>();
    let visible = diagnostics
        .into_iter()
        .filter(|diagnostic| !fingerprints.contains(diagnostic.fingerprint.as_str()))
        .collect();
    Ok(BaselineApplicationResult {
        diagnostics: visible,
        ignored: comparison.ignored_diagnostics,
        stale_items: comparison.stale_items,
    })
}

struct BaselineApplicationResult {
    diagnostics: Vec<Diagnostic>,
    ignored: usize,
    stale_items: Vec<BaselineItem>,
}

fn stable_fingerprint(
    diagnostic: &Diagnostic,
    project: &ProjectSnapshot,
    scan: ScanContext<'_>,
) -> String {
    let package = diagnostic_package(diagnostic, project);
    let file = diagnostic
        .span
        .as_ref()
        .map(|span| normalized_file_path(&span.file, project, scan))
        .unwrap_or_else(|| "workspace".to_string());
    let anchor = stable_anchor(diagnostic, project, &package);
    let kind = normalize_fingerprint_part(&diagnostic.title);

    [
        normalize_identifier_part(&diagnostic.id),
        normalize_fingerprint_part(&package),
        normalize_path_part(&file),
        anchor,
        kind,
    ]
    .join(":")
}

fn diagnostic_package(diagnostic: &Diagnostic, project: &ProjectSnapshot) -> String {
    if let Some(package) = &diagnostic.package {
        return package.clone();
    }
    diagnostic
        .span
        .as_ref()
        .and_then(|span| source_file_for_span(span, project, None))
        .map(|file| file.package.clone())
        .unwrap_or_else(|| "workspace".to_string())
}

fn stable_anchor(diagnostic: &Diagnostic, project: &ProjectSnapshot, package: &str) -> String {
    if let Some(route) = matching_route(diagnostic, project, package) {
        return format!(
            "route-{}-{}",
            normalize_identifier_part(route.method.as_str()),
            normalize_route_path(&route.canonical_path)
        );
    }

    if let Some((file, span)) = diagnostic.span.as_ref().and_then(|span| {
        source_file_for_span(span, project, Some(package)).map(|file| (file, span))
    }) {
        if let Some(function) = file
            .functions
            .iter()
            .filter(|function| function.contains_line(span.line))
            .min_by_key(|function| function.end_line.saturating_sub(function.start_line))
        {
            let mut symbol = function.module_path.clone();
            symbol.push(function.name.clone());
            return format!("symbol-{}", normalize_fingerprint_part(&symbol.join("::")));
        }

        return format!("line-{}", span.line);
    }

    diagnostic
        .evidence
        .first()
        .map(evidence_anchor)
        .unwrap_or_else(|| "package".to_string())
}

fn matching_route<'a>(
    diagnostic: &Diagnostic,
    project: &'a ProjectSnapshot,
    package: &str,
) -> Option<&'a RouteInfo> {
    let span = diagnostic.span.as_ref()?;
    project
        .route_index
        .routes
        .iter()
        .find(|route| route.package == package && spans_match(&route.span, span))
}

fn source_file_for_span<'a>(
    span: &SourceSpan,
    project: &'a ProjectSnapshot,
    package: Option<&str>,
) -> Option<&'a SourceFile> {
    project.source_index.files.iter().find(|file| {
        let package_matches = match package {
            Some(package) => file.package == package,
            None => true,
        };
        package_matches && span_matches_file(span, file)
    })
}

fn span_matches_file(span: &SourceSpan, file: &SourceFile) -> bool {
    span.file == file.relative_path
        || span.file == file.path
        || normalize_path_part(span.file.as_str())
            == normalize_path_part(file.relative_path.as_str())
        || normalize_path_part(span.file.as_str()) == normalize_path_part(file.path.as_str())
}

fn spans_match(left: &SourceSpan, right: &SourceSpan) -> bool {
    left.line == right.line
        && (left.file == right.file
            || normalize_path_part(left.file.as_str()) == normalize_path_part(right.file.as_str()))
}

fn normalized_file_path(
    file: &Utf8Path,
    project: &ProjectSnapshot,
    scan: ScanContext<'_>,
) -> String {
    if file.is_absolute() {
        if let Ok(relative) = file.strip_prefix(scan.workspace_root) {
            return relative.to_string();
        }
        if let Some(source_file) = project
            .source_index
            .files
            .iter()
            .find(|source_file| source_file.path == file)
        {
            return source_file.relative_path.to_string();
        }
    }

    file.to_string()
}

fn evidence_anchor(evidence: &Evidence) -> String {
    format!(
        "fact-{}-{}",
        normalize_identifier_part(&evidence.kind),
        normalize_fingerprint_part(&evidence.value)
    )
}

fn normalize_route_path(path: &str) -> String {
    let normalized = path
        .chars()
        .map(|character| match character {
            '/' => '/',
            '{' | '}' | '*' => character,
            character if character.is_ascii_alphanumeric() => character.to_ascii_lowercase(),
            _ => '-',
        })
        .collect::<String>();
    trim_separator_runs(&normalized, '-')
}

fn normalize_path_part(path: impl AsRef<str>) -> String {
    let normalized = path
        .as_ref()
        .replace('\\', "/")
        .trim_start_matches("./")
        .chars()
        .map(|character| match character {
            '/' | '.' | '_' | '-' => character,
            character if character.is_ascii_alphanumeric() => character,
            _ => '-',
        })
        .collect::<String>();
    let normalized = trim_separator_runs(&normalized, '-');
    if normalized.is_empty() {
        "workspace".to_string()
    } else {
        normalized
    }
}

fn normalize_fingerprint_part(value: &str) -> String {
    let normalized = value
        .chars()
        .map(|character| match character {
            character if character.is_ascii_alphanumeric() => character.to_ascii_lowercase(),
            '_' | '-' => character,
            _ => '-',
        })
        .collect::<String>();
    let normalized = trim_separator_runs(&normalized, '-');
    if normalized.is_empty() {
        "unknown".to_string()
    } else {
        normalized
    }
}

fn normalize_identifier_part(value: &str) -> String {
    let normalized = value
        .chars()
        .map(|character| match character {
            character if character.is_ascii_alphanumeric() => character,
            '_' | '-' => character,
            _ => '-',
        })
        .collect::<String>();
    let normalized = trim_separator_runs(&normalized, '-');
    if normalized.is_empty() {
        "unknown".to_string()
    } else {
        normalized
    }
}

fn trim_separator_runs(value: &str, separator: char) -> String {
    let mut output = String::new();
    let mut previous_separator = false;
    for character in value.chars() {
        if character == separator {
            if !previous_separator {
                output.push(character);
            }
            previous_separator = true;
        } else {
            output.push(character);
            previous_separator = false;
        }
    }
    output.trim_matches(separator).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FailOn, Profile, ReportMode};

    #[test]
    fn introduced_only_uses_fingerprint_as_primary_identity(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let unchanged = diagnostic("AXDTEST", "src/main.rs", 4, "same-fingerprint");
        let introduced = diagnostic("AXDTEST", "src/lib.rs", 8, "new-fingerprint");
        let report = report(vec![unchanged, introduced]);

        let report = apply_introduced_only(
            report,
            comparison(["same-fingerprint"], Vec::new(), Vec::new()),
        );

        assert_eq!(report.mode(), ReportMode::IntroducedOnly);
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].fingerprint, "new-fingerprint");
        let diff = report.diff().ok_or("diff metadata should be present")?;
        assert_eq!(diff.base_diagnostic_count, 1);
        assert_eq!(diff.current_diagnostic_count, 2);
        assert_eq!(diff.unchanged_diagnostic_count, 1);
        assert_eq!(diff.introduced_diagnostic_count, 1);
        Ok(())
    }

    #[test]
    fn introduced_only_changed_ranges_are_secondary_and_do_not_hide_new_route_identity(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let in_changed_range = diagnostic("AXDTEST", "src/main.rs", 12, "new-in-range");
        let outside_changed_range = diagnostic("AXDTEST", "src/main.rs", 40, "new-out-of-range");
        let route_outside_changed_range = diagnostic(
            "AXD3005",
            "src/routes.rs",
            80,
            "AXD3005:app:src/routes.rs:route-get-/new:missing-route-middleware",
        );
        let report = report(vec![
            in_changed_range,
            outside_changed_range,
            route_outside_changed_range,
        ]);

        let report = apply_introduced_only(
            report,
            comparison(
                [],
                Vec::new(),
                vec![SourceRange::new("src/main.rs", 10, 1, 20, 1, None)],
            ),
        );

        let fingerprints = report
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.fingerprint.as_str())
            .collect::<BTreeSet<_>>();
        assert!(fingerprints.contains("new-in-range"));
        assert!(fingerprints
            .contains("AXD3005:app:src/routes.rs:route-get-/new:missing-route-middleware"));
        assert!(!fingerprints.contains("new-out-of-range"));
        let diff = report.diff().ok_or("diff metadata should be present")?;
        assert_eq!(diff.scoped_out_diagnostic_count, 1);
        assert_eq!(diff.introduced_diagnostic_count, 2);
        Ok(())
    }

    fn diagnostic(id: &str, file: &str, line: usize, fingerprint: &str) -> Diagnostic {
        Diagnostic::builder(id, "Example diagnostic", Category::Project, Severity::Warn)
            .span(SourceSpan::new(file, line, 1))
            .message("Example message")
            .fingerprint(fingerprint)
            .build()
    }

    fn report(diagnostics: Vec<Diagnostic>) -> DoctorReport {
        DoctorReport::new("/workspace", Profile::Prod, FailOn::Error, diagnostics)
    }

    fn comparison<const N: usize>(
        base_fingerprints: [&str; N],
        changed_files: Vec<Utf8PathBuf>,
        changed_ranges: Vec<SourceRange>,
    ) -> IntroducedOnlyComparison {
        IntroducedOnlyComparison {
            base_fingerprints: base_fingerprints.into_iter().map(str::to_string).collect(),
            base_diagnostic_count: N,
            base: Some("base-report.json".to_string()),
            head: None,
            changed_files,
            changed_ranges,
        }
    }
}
