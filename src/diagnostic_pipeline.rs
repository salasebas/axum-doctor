use camino::Utf8Path;

use crate::config::DoctorConfig;
use crate::model::{
    Baseline, Category, Confidence, Diagnostic, DoctorReport, Evidence, ProjectSnapshot, RouteInfo,
    Severity, SourceFile, SourceSpan, Suppression,
};
use crate::rule::{built_in_metadata, RuleExecutionMode, RuleMetadata, RuleMetadataSpec};
use web_doctor_core::{DiagnosticPolicy, IntroducedOnlyComparison, ProcessedDiagnostics};

struct ScanContext<'a> {
    files: &'a [SourceFile],
    routes: &'a [RouteInfo],
    workspace_root: &'a Utf8Path,
}

pub(crate) fn pipeline_diagnostic_metadata() -> Vec<RuleMetadata> {
    vec![unused_suppression_metadata()]
}

pub(crate) fn process_diagnostics(
    raw: Vec<Diagnostic>,
    project: &mut ProjectSnapshot,
    config: &DoctorConfig,
    baseline: Option<&Baseline>,
) -> ProcessedDiagnostics {
    let scan = ScanContext {
        files: &project.source_index.files,
        routes: &project.route_index.routes,
        workspace_root: &project.workspace.root,
    };
    let policy = DiagnosticPolicy {
        rules: &config.rules,
        include_low_confidence: config.include_low_confidence,
        suppression: &config.suppression,
        baseline,
    };
    policy.process(
        raw,
        &mut project.source_index.suppressions,
        |diagnostic| stable_fingerprint(diagnostic, &scan),
        |suppression| Some(unused_suppression_diagnostic(suppression)),
    )
}

pub(crate) fn apply_introduced_only(
    report: DoctorReport,
    comparison: IntroducedOnlyComparison,
) -> DoctorReport {
    web_doctor_core::apply_introduced_only(report, comparison, diagnostic_has_route_identity)
}

fn diagnostic_has_route_identity(diagnostic: &Diagnostic) -> bool {
    diagnostic
        .fingerprint
        .split(':')
        .any(|part| part.starts_with("route-"))
}

fn unused_suppression_diagnostic(suppression: &Suppression) -> Diagnostic {
    unused_suppression_metadata()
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

fn unused_suppression_metadata() -> RuleMetadata {
    built_in_metadata(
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

fn stable_fingerprint(diagnostic: &Diagnostic, project: &ScanContext<'_>) -> String {
    let package = diagnostic_package(diagnostic, project);
    let file = diagnostic
        .span
        .as_ref()
        .map(|span| normalized_file_path(&span.file, project))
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

fn diagnostic_package(diagnostic: &Diagnostic, project: &ScanContext<'_>) -> String {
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

fn stable_anchor(diagnostic: &Diagnostic, project: &ScanContext<'_>, package: &str) -> String {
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
    project: &'a ScanContext<'_>,
    package: &str,
) -> Option<&'a RouteInfo> {
    let span = diagnostic.span.as_ref()?;
    project
        .routes
        .iter()
        .find(|route| route.package == package && spans_match(&route.span, span))
}

fn source_file_for_span<'a>(
    span: &SourceSpan,
    project: &'a ScanContext<'_>,
    package: Option<&str>,
) -> Option<&'a SourceFile> {
    project.files.iter().find(|file| {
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

fn normalized_file_path(file: &Utf8Path, project: &ScanContext<'_>) -> String {
    if file.is_absolute() {
        if let Ok(relative) = file.strip_prefix(project.workspace_root) {
            return relative.to_string();
        }
        if let Some(source_file) = project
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
    use crate::model::{FailOn, Profile, SourceRange};
    use camino::Utf8PathBuf;
    use std::collections::BTreeSet;
    use web_doctor_core::ReportMode;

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
