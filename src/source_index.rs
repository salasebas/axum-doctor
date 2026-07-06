use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use ignore::WalkBuilder;
use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{UseTree, Visibility};

use crate::cache::stable_hash;
use crate::config::DoctorConfig;
use crate::model::{
    FileOverlay, FunctionInfo, ModuleDeclaration, ModuleKind, PackageInfo, SourceFile, SourceIndex,
    SourceSpan, Suppression, UseImport,
};
use crate::path_filter::PathFilter;
use crate::{DoctorError, DoctorResult};

/// Build a source index for selected packages.
#[allow(dead_code)]
pub fn build_source_index(
    packages: &[&PackageInfo],
    config: &DoctorConfig,
) -> DoctorResult<SourceIndex> {
    build_source_index_with_overlays(packages, config, &[])
}

/// Build a source index while applying in-memory file overlays.
pub fn build_source_index_with_overlays(
    packages: &[&PackageInfo],
    config: &DoctorConfig,
    overlays: &[FileOverlay],
) -> DoctorResult<SourceIndex> {
    let mut index = SourceIndex::default();
    for package in packages {
        scan_package(package, config, overlays, &mut index)?;
    }
    index.files.sort_by(|left, right| {
        left.package
            .cmp(&right.package)
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });
    index.suppressions.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.start_line.cmp(&right.start_line))
            .then_with(|| left.rule_id.cmp(&right.rule_id))
    });
    Ok(index)
}

fn scan_package(
    package: &PackageInfo,
    config: &DoctorConfig,
    overlays: &[FileOverlay],
    index: &mut SourceIndex,
) -> DoctorResult<()> {
    let filter = PathFilter::new(
        filter_root(package, config),
        &config.paths.include,
        &config.paths.exclude,
    )?;
    let boundary = SourceBoundary::new(package, config)?;
    let package_overlays = package_overlays(package, overlays, &boundary)?;
    let mut seen_paths = BTreeSet::new();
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

        if !path.is_file() || path.extension() != Some("rs") || !filter.should_scan(&path) {
            continue;
        }

        if !boundary.source_path_is_inside_workspace(&path)? {
            continue;
        }

        seen_paths.insert(path.clone());
        let file = read_source_file(package, &path, package_overlays.get(&path).copied())?;
        index.suppressions.extend(parse_suppressions(&file));
        index.files.push(file);
    }

    for (path, overlay) in package_overlays {
        if seen_paths.contains(&path)
            || path.extension() != Some("rs")
            || !filter.should_scan(&path)
        {
            continue;
        }
        let file = read_source_file(package, &path, Some(overlay))?;
        index.suppressions.extend(parse_suppressions(&file));
        index.files.push(file);
    }

    Ok(())
}

fn filter_root<'a>(package: &'a PackageInfo, config: &'a DoctorConfig) -> &'a Utf8Path {
    if config.origin.workspace_root.as_str().is_empty() {
        &package.package_root
    } else {
        &config.origin.workspace_root
    }
}

fn read_source_file(
    package: &PackageInfo,
    path: &Utf8Path,
    overlay: Option<&FileOverlay>,
) -> DoctorResult<SourceFile> {
    let text = if let Some(overlay) = overlay {
        overlay.text.clone()
    } else {
        fs::read_to_string(path).map_err(|source| DoctorError::Io {
            message: format!("failed to read source file `{path}`"),
            source: source.to_string(),
        })?
    };
    let content_hash = stable_hash(&text);
    let overlay_version = overlay.map(|overlay| overlay.version.clone());
    let relative_path = path
        .strip_prefix(&package.package_root)
        .map(Utf8Path::to_path_buf)
        .unwrap_or_else(|_| path.to_path_buf());

    let module_path = file_module_path(&relative_path);
    let (parsed, parse_error, facts) = match syn::parse_file(&text) {
        Ok(file) => (
            true,
            None,
            collect_source_facts(&text, &file, &relative_path, &module_path),
        ),
        Err(error) => (false, Some(error.to_string()), SourceFacts::default()),
    };

    Ok(SourceFile {
        package: package.name.clone(),
        path: path.to_path_buf(),
        relative_path,
        module_path,
        text,
        parsed,
        parse_error,
        modules: facts.modules,
        uses: facts.uses,
        functions: facts.functions,
        overlay_version,
        content_hash,
    })
}

#[derive(Debug, Clone)]
struct SourceBoundary {
    workspace_root: Utf8PathBuf,
    package_root: Utf8PathBuf,
}

impl SourceBoundary {
    fn new(package: &PackageInfo, config: &DoctorConfig) -> DoctorResult<Self> {
        let workspace_root = canonicalize_utf8(filter_root(package, config), "workspace root")?;
        let package_root = canonicalize_utf8(&package.package_root, "package root")?;
        Ok(Self {
            workspace_root,
            package_root,
        })
    }

    fn source_path_is_inside_workspace(&self, path: &Utf8Path) -> DoctorResult<bool> {
        let canonical_path = canonicalize_utf8(path, "source file")?;
        Ok(is_within(&self.workspace_root, &canonical_path))
    }

    fn overlay_path_is_allowed(&self, path: &Utf8Path) -> DoctorResult<bool> {
        if has_parent_dir(path) {
            return Ok(false);
        }
        let canonical_ancestor = canonical_existing_ancestor(path)?;
        Ok(is_within(&self.workspace_root, &canonical_ancestor)
            && is_within(&self.package_root, &canonical_ancestor))
    }
}

fn package_overlays<'a>(
    package: &PackageInfo,
    overlays: &'a [FileOverlay],
    boundary: &SourceBoundary,
) -> DoctorResult<BTreeMap<Utf8PathBuf, &'a FileOverlay>> {
    let mut package_overlays = BTreeMap::new();
    for overlay in overlays {
        if let Some(path) = overlay_path_for_package(package, overlay, boundary)? {
            package_overlays.insert(path, overlay);
        }
    }
    Ok(package_overlays)
}

fn overlay_path_for_package(
    package: &PackageInfo,
    overlay: &FileOverlay,
    boundary: &SourceBoundary,
) -> DoctorResult<Option<Utf8PathBuf>> {
    if has_parent_dir(&overlay.path) {
        return Ok(None);
    }

    let path = if overlay.path.is_absolute() {
        if !overlay.path.starts_with(&package.package_root) {
            return Ok(None);
        }
        overlay.path.clone()
    } else {
        package.package_root.join(&overlay.path)
    };

    if boundary.overlay_path_is_allowed(&path)? {
        Ok(Some(path))
    } else {
        Ok(None)
    }
}

fn canonicalize_utf8(path: &Utf8Path, label: &str) -> DoctorResult<Utf8PathBuf> {
    let canonical = fs::canonicalize(path).map_err(|source| DoctorError::Io {
        message: format!("failed to canonicalize {label} `{path}`"),
        source: source.to_string(),
    })?;
    Utf8PathBuf::from_path_buf(canonical).map_err(|_| DoctorError::Io {
        message: format!("canonical {label} path is not valid UTF-8"),
        source: String::new(),
    })
}

fn canonical_existing_ancestor(path: &Utf8Path) -> DoctorResult<Utf8PathBuf> {
    let mut candidate = path;
    loop {
        if candidate.exists() {
            return canonicalize_utf8(candidate, "overlay path");
        }
        let Some(parent) = candidate.parent() else {
            return Err(DoctorError::Io {
                message: format!("failed to resolve overlay path `{path}`"),
                source: "no existing ancestor".to_string(),
            });
        };
        candidate = parent;
    }
}

fn is_within(root: &Utf8Path, path: &Utf8Path) -> bool {
    path == root || path.starts_with(root)
}

fn has_parent_dir(path: &Utf8Path) -> bool {
    path.components()
        .any(|component| matches!(component, Utf8Component::ParentDir))
}

fn collect_source_facts(
    text: &str,
    file: &syn::File,
    relative_path: &Utf8Path,
    module_path: &[String],
) -> SourceFacts {
    let mut collector = SourceCollector {
        text,
        relative_path: relative_path.to_path_buf(),
        module_path: module_path.to_vec(),
        facts: SourceFacts::default(),
    };
    collector.visit_file(file);
    collector.facts
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SourceFacts {
    modules: Vec<ModuleDeclaration>,
    uses: Vec<UseImport>,
    functions: Vec<FunctionInfo>,
}

struct SourceCollector<'a> {
    text: &'a str,
    relative_path: Utf8PathBuf,
    module_path: Vec<String>,
    facts: SourceFacts,
}

impl<'ast> Visit<'ast> for SourceCollector<'_> {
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

        self.facts.functions.push(FunctionInfo {
            name: function.sig.ident.to_string(),
            module_path: self.module_path.clone(),
            is_async: function.sig.asyncness.is_some(),
            start_line: start,
            end_line: end,
            body,
            signature,
            is_handler: false,
        });
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let is_public = matches!(item.vis, Visibility::Public(_));
        let start = span_start(item.span());
        let span = SourceSpan::new(
            self.relative_path.clone(),
            start.line.max(1),
            start.column + 1,
        );
        collect_use_tree(
            &item.tree,
            &mut Vec::new(),
            &self.module_path,
            is_public,
            span,
            &mut self.facts.uses,
        );
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let mut module_path = self.module_path.clone();
        module_path.push(module.ident.to_string());
        let start = span_start(module.span());
        self.facts.modules.push(ModuleDeclaration {
            name: module.ident.to_string(),
            module_path: module_path.clone(),
            kind: if module.content.is_some() {
                ModuleKind::Inline
            } else {
                ModuleKind::FileBacked
            },
            span: SourceSpan::new(
                self.relative_path.clone(),
                start.line.max(1),
                start.column + 1,
            ),
        });

        let Some((_, items)) = &module.content else {
            return;
        };

        self.module_path.push(module.ident.to_string());
        for item in items {
            self.visit_item(item);
        }
        self.module_path.pop();
    }
}

fn collect_use_tree(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    module_path: &[String],
    is_public: bool,
    span: SourceSpan,
    uses: &mut Vec<UseImport>,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_use_tree(&path.tree, prefix, module_path, is_public, span, uses);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let mut target = prefix.clone();
            target.push(name.ident.to_string());
            uses.push(UseImport {
                module_path: module_path.to_vec(),
                alias: name.ident.to_string(),
                target,
                is_public,
                is_glob: false,
                span,
            });
        }
        UseTree::Rename(rename) => {
            let mut target = prefix.clone();
            target.push(rename.ident.to_string());
            uses.push(UseImport {
                module_path: module_path.to_vec(),
                alias: rename.rename.to_string(),
                target,
                is_public,
                is_glob: false,
                span,
            });
        }
        UseTree::Glob(_) => {
            uses.push(UseImport {
                module_path: module_path.to_vec(),
                alias: "*".to_string(),
                target: prefix.clone(),
                is_public,
                is_glob: true,
                span,
            });
        }
        UseTree::Group(group) => {
            for tree in &group.items {
                collect_use_tree(tree, prefix, module_path, is_public, span.clone(), uses);
            }
        }
    }
}

fn file_module_path(relative_path: &Utf8Path) -> Vec<String> {
    let Some(source_path) = relative_path.as_str().strip_prefix("src/") else {
        return Vec::new();
    };
    if matches!(source_path, "lib.rs" | "main.rs") {
        return Vec::new();
    }

    let mut segments = source_path.split('/').collect::<Vec<_>>();
    if segments.last() == Some(&"mod.rs") {
        segments.pop();
    } else {
        let Some(last) = segments.last_mut() else {
            return Vec::new();
        };
        let Some(stem) = last.strip_suffix(".rs") else {
            return Vec::new();
        };
        *last = stem;
    }

    segments
        .into_iter()
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect()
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

    for comment in comment_lines(&file.text) {
        let Some(comment_index) = comment.text.find("axum-doctor:") else {
            continue;
        };
        let directive = comment.text[comment_index + "axum-doctor:".len()..].trim();

        if let Some(rest) = directive.strip_prefix("ignore ") {
            if let Some((rule_id, reason)) = parse_rule_and_reason(rest) {
                suppressions.push(Suppression {
                    rule_id,
                    file: file.relative_path.clone(),
                    start_line: comment.line,
                    end_line: comment.line + 1,
                    reason,
                    used: false,
                });
            }
        } else if let Some(rest) = directive.strip_prefix("begin-ignore ") {
            if let Some((rule_id, reason)) = parse_rule_and_reason(rest) {
                open_blocks.push((rule_id, comment.line, reason));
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
                    end_line: comment.line,
                    reason,
                    used: false,
                });
            }
        }
    }

    suppressions
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommentLine {
    line: usize,
    text: String,
}

fn comment_lines(text: &str) -> Vec<CommentLine> {
    let bytes = text.as_bytes();
    let mut comments = Vec::new();
    let mut index = 0;
    let mut line = 1;

    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                line += 1;
                index += 1;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index = collect_line_comment(text, index, line, &mut comments);
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = collect_block_comment(text, index, &mut line, &mut comments);
            }
            b'"' => {
                index = skip_cooked_string(bytes, index, &mut line);
            }
            b'\'' => {
                index = skip_char_literal(bytes, index);
            }
            b'b' if bytes.get(index + 1) == Some(&b'"') => {
                index = skip_cooked_string(bytes, index + 1, &mut line);
            }
            b'b' if bytes.get(index + 1) == Some(&b'\'') => {
                index = skip_char_literal(bytes, index + 1);
            }
            b'c' if bytes.get(index + 1) == Some(&b'"') => {
                index = skip_cooked_string(bytes, index + 1, &mut line);
            }
            b'r' => {
                if let Some(next_index) = skip_raw_string(bytes, index, &mut line) {
                    index = next_index;
                } else {
                    index += 1;
                }
            }
            b'b' if bytes.get(index + 1) == Some(&b'r') => {
                if let Some(next_index) = skip_raw_string(bytes, index + 1, &mut line) {
                    index = next_index;
                } else {
                    index += 1;
                }
            }
            b'c' if bytes.get(index + 1) == Some(&b'r') => {
                if let Some(next_index) = skip_raw_string(bytes, index + 1, &mut line) {
                    index = next_index;
                } else {
                    index += 1;
                }
            }
            _ => {
                index += 1;
            }
        }
    }

    comments
}

fn collect_line_comment(
    text: &str,
    comment_start: usize,
    line: usize,
    comments: &mut Vec<CommentLine>,
) -> usize {
    let content_start = comment_start + 2;
    let line_end = text[content_start..]
        .find('\n')
        .map_or(text.len(), |offset| content_start + offset);
    comments.push(CommentLine {
        line,
        text: text[content_start..line_end].to_string(),
    });
    line_end
}

fn collect_block_comment(
    text: &str,
    comment_start: usize,
    line: &mut usize,
    comments: &mut Vec<CommentLine>,
) -> usize {
    let bytes = text.as_bytes();
    let mut index = comment_start + 2;
    let mut depth = 1;
    let mut segment_start = index;
    let mut segment_line = *line;

    while index < bytes.len() {
        if bytes[index] == b'\n' {
            comments.push(CommentLine {
                line: segment_line,
                text: text[segment_start..index].to_string(),
            });
            *line += 1;
            index += 1;
            segment_start = index;
            segment_line = *line;
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            depth += 1;
            index += 2;
        } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
            depth -= 1;
            if depth == 0 {
                comments.push(CommentLine {
                    line: segment_line,
                    text: text[segment_start..index].to_string(),
                });
                return index + 2;
            }
            index += 2;
        } else {
            index += 1;
        }
    }

    if segment_start < text.len() {
        comments.push(CommentLine {
            line: segment_line,
            text: text[segment_start..].to_string(),
        });
    }
    index
}

fn skip_char_literal(bytes: &[u8], quote_index: usize) -> usize {
    let Some(first) = bytes.get(quote_index + 1) else {
        return quote_index + 1;
    };
    if (*first == b'_' || first.is_ascii_alphabetic())
        && bytes.get(quote_index + 2) != Some(&b'\'')
        && bytes.get(quote_index + 2) != Some(&b'\n')
    {
        return quote_index + 1;
    }

    let mut index = quote_index + 2;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' => return index + 1,
            b'\n' => return quote_index + 1,
            _ => index += 1,
        }
    }
    quote_index + 1
}

fn skip_cooked_string(bytes: &[u8], quote_index: usize, line: &mut usize) -> usize {
    let mut index = quote_index + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                if bytes.get(index + 1) == Some(&b'\n') {
                    *line += 1;
                }
                index = (index + 2).min(bytes.len());
            }
            b'\n' => {
                *line += 1;
                index += 1;
            }
            b'"' => return index + 1,
            _ => index += 1,
        }
    }
    index
}

fn skip_raw_string(bytes: &[u8], raw_prefix_index: usize, line: &mut usize) -> Option<usize> {
    let mut quote_index = raw_prefix_index + 1;
    while bytes.get(quote_index) == Some(&b'#') {
        quote_index += 1;
    }
    if bytes.get(quote_index) != Some(&b'"') {
        return None;
    }

    let hash_count = quote_index - raw_prefix_index - 1;
    let mut index = quote_index + 1;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            *line += 1;
            index += 1;
        } else if bytes[index] == b'"' && raw_string_hashes_close(bytes, index, hash_count) {
            return Some(index + 1 + hash_count);
        } else {
            index += 1;
        }
    }
    Some(index)
}

fn raw_string_hashes_close(bytes: &[u8], quote_index: usize, hash_count: usize) -> bool {
    (0..hash_count).all(|offset| bytes.get(quote_index + 1 + offset) == Some(&b'#'))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn source_file(text: &str) -> SourceFile {
        SourceFile {
            package: "fixture".to_string(),
            path: Utf8PathBuf::from("src/lib.rs"),
            relative_path: Utf8PathBuf::from("src/lib.rs"),
            module_path: Vec::new(),
            text: text.to_string(),
            parsed: true,
            parse_error: None,
            modules: Vec::new(),
            uses: Vec::new(),
            functions: Vec::new(),
            overlay_version: None,
            content_hash: stable_hash(text),
        }
    }

    #[test]
    fn parses_line_and_block_comment_suppressions() {
        let suppressions = parse_suppressions(&source_file(
            r#"
// axum-doctor: ignore AXD7003 reason="accepted line"
const JWT_SECRET: &str = "AXUM_DOCTOR_TEST_SENTINEL_DO_NOT_USE";

/* axum-doctor: begin-ignore AXD7002 reason="accepted block" */
fn handler() {}
/* axum-doctor: end-ignore AXD7002 */
"#,
        ));

        assert_eq!(suppressions.len(), 2);
        assert!(suppressions.iter().any(|suppression| {
            suppression.rule_id == "AXD7003"
                && suppression.start_line == 2
                && suppression.end_line == 3
                && suppression.reason.as_deref() == Some("accepted line")
        }));
        assert!(suppressions.iter().any(|suppression| {
            suppression.rule_id == "AXD7002"
                && suppression.start_line == 5
                && suppression.end_line == 7
                && suppression.reason.as_deref() == Some("accepted block")
        }));
    }

    #[test]
    fn ignores_suppression_text_outside_comments() {
        let suppressions = parse_suppressions(&source_file(
            r###"
const FROM_STRING: &str = "axum-doctor: ignore AXD7003 reason=\"not a comment\"";
const FROM_RAW_STRING: &str = r#"axum-doctor: ignore AXD7003 reason="not a comment""#;
fn axum_doctor_ignore_axd7003() {}
macro_rules! marker {
    ($($tokens:tt)*) => {};
}
marker!(axum-doctor: ignore AXD7003 reason = "not a comment");
"###,
        ));

        assert!(suppressions.is_empty());
    }
}
