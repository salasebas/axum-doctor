use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use ignore::WalkBuilder;
use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::Visit;

use crate::config::DoctorConfig;
use crate::model::{FunctionInfo, PackageInfo, SourceFile, SourceIndex, Suppression};
use crate::{DoctorError, DoctorResult};

/// Build a source index for selected packages.
pub fn build_source_index(
    packages: &[&PackageInfo],
    config: &DoctorConfig,
) -> DoctorResult<SourceIndex> {
    let mut index = SourceIndex::default();
    for package in packages {
        scan_package(package, config, &mut index)?;
    }
    Ok(index)
}

fn scan_package(
    package: &PackageInfo,
    config: &DoctorConfig,
    index: &mut SourceIndex,
) -> DoctorResult<()> {
    let mut builder = WalkBuilder::new(&package.package_root);
    builder
        .standard_filters(config.respect_gitignore)
        .git_ignore(config.respect_gitignore)
        .git_global(config.respect_gitignore)
        .git_exclude(config.respect_gitignore)
        .hidden(false);

    for entry in builder.build() {
        let entry = entry.map_err(|source| DoctorError::Io {
            message: format!("failed to walk `{}`", package.package_root),
            source: source.to_string(),
        })?;
        let path = match Utf8PathBuf::from_path_buf(entry.path().to_path_buf()) {
            Ok(path) => path,
            Err(path) => {
                return Err(DoctorError::Io {
                    message: format!("path is not valid UTF-8: {}", path.display()),
                    source: String::new(),
                });
            }
        };

        if !path.is_file() || path.extension() != Some("rs") || is_excluded(&path, config) {
            continue;
        }

        let file = read_source_file(package, &path)?;
        index.suppressions.extend(parse_suppressions(&file));
        index.files.push(file);
    }

    Ok(())
}

fn is_excluded(path: &Utf8Path, config: &DoctorConfig) -> bool {
    let path_text = path.as_str();
    config.paths.exclude.iter().any(|pattern| {
        let trimmed = pattern.trim_end_matches("/**");
        !trimmed.is_empty() && path_text.contains(trimmed)
    })
}

fn read_source_file(package: &PackageInfo, path: &Utf8Path) -> DoctorResult<SourceFile> {
    let text = fs::read_to_string(path).map_err(|source| DoctorError::Io {
        message: format!("failed to read source file `{path}`"),
        source: source.to_string(),
    })?;
    let relative_path = path
        .strip_prefix(&package.package_root)
        .map(Utf8Path::to_path_buf)
        .unwrap_or_else(|_| path.to_path_buf());

    let (parsed, parse_error, functions) = match syn::parse_file(&text) {
        Ok(file) => (true, None, collect_functions(&text, &file)),
        Err(error) => (false, Some(error.to_string()), Vec::new()),
    };

    Ok(SourceFile {
        package: package.name.clone(),
        path: path.to_path_buf(),
        relative_path,
        text,
        parsed,
        parse_error,
        functions,
    })
}

fn collect_functions(text: &str, file: &syn::File) -> Vec<FunctionInfo> {
    let mut collector = FunctionCollector {
        text,
        functions: Vec::new(),
    };
    collector.visit_file(file);
    collector.functions
}

struct FunctionCollector<'a> {
    text: &'a str,
    functions: Vec<FunctionInfo>,
}

impl<'ast> Visit<'ast> for FunctionCollector<'_> {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        let span = function.span();
        let block_span = function.block.span();
        let start = span_start(span).line.max(1);
        let end = span_end(block_span).line.max(start);
        let body = line_range(self.text, start, end);
        let signature = line_range(self.text, start, start)
            .split('{')
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();

        self.functions.push(FunctionInfo {
            name: function.sig.ident.to_string(),
            is_async: function.sig.asyncness.is_some(),
            start_line: start,
            end_line: end,
            body,
            signature,
            is_handler: false,
        });
    }
}

fn span_start(span: Span) -> proc_macro2::LineColumn {
    span.start()
}

fn span_end(span: Span) -> proc_macro2::LineColumn {
    span.end()
}

fn line_range(text: &str, start: usize, end: usize) -> String {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let line_number = index + 1;
            (line_number >= start && line_number <= end).then_some(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_suppressions(file: &SourceFile) -> Vec<Suppression> {
    let mut suppressions = Vec::new();
    let mut open_blocks: Vec<(String, usize, Option<String>)> = Vec::new();

    for (index, line) in file.text.lines().enumerate() {
        let line_number = index + 1;
        let Some(comment_index) = line.find("axum-doctor:") else {
            continue;
        };
        let directive = line[comment_index + "axum-doctor:".len()..].trim();

        if let Some(rest) = directive.strip_prefix("ignore ") {
            if let Some((rule_id, reason)) = parse_rule_and_reason(rest) {
                suppressions.push(Suppression {
                    rule_id,
                    file: file.relative_path.clone(),
                    start_line: line_number,
                    end_line: line_number + 1,
                    reason,
                    used: false,
                });
            }
        } else if let Some(rest) = directive.strip_prefix("begin-ignore ") {
            if let Some((rule_id, reason)) = parse_rule_and_reason(rest) {
                open_blocks.push((rule_id, line_number, reason));
            }
        } else if let Some(rest) = directive.strip_prefix("end-ignore ") {
            let rule_id = rest.split_whitespace().next().unwrap_or_default();
            if let Some(position) = open_blocks
                .iter()
                .rposition(|(open_rule, _, _)| open_rule == rule_id)
            {
                let (rule_id, start_line, reason) = open_blocks.remove(position);
                suppressions.push(Suppression {
                    rule_id,
                    file: file.relative_path.clone(),
                    start_line,
                    end_line: line_number,
                    reason,
                    used: false,
                });
            }
        }
    }

    suppressions
}

fn parse_rule_and_reason(rest: &str) -> Option<(String, Option<String>)> {
    let mut parts = rest.split_whitespace();
    let rule_id = parts.next()?.to_string();
    let reason = rest
        .split("reason=")
        .nth(1)
        .map(|value| value.trim().trim_matches('"').to_string())
        .filter(|value| !value.is_empty());
    Some((rule_id, reason))
}
