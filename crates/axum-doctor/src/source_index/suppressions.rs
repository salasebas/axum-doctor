use crate::model::{SourceFile, Suppression};
use crate::rules::retired_rule;

pub(super) fn parse_suppressions(file: &SourceFile) -> Vec<Suppression> {
    let mut suppressions = Vec::new();
    let mut open_blocks: Vec<(String, usize, Option<String>)> = Vec::new();

    for comment in comment_lines(&file.text) {
        let Some((_, directive)) = ["web-doctor:", "axum-doctor:"]
            .into_iter()
            .filter_map(|marker| comment.text.split_once(marker))
            .min_by_key(|(prefix, _)| prefix.len())
        else {
            continue;
        };
        let directive = directive.trim();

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
    let rule_id = rest.split_whitespace().next()?;
    if retired_rule(rule_id).is_some() {
        return None;
    }
    let reason = rest
        .split("reason=")
        .nth(1)
        .map(|value| value.trim().trim_matches('"').to_string())
        .filter(|value| !value.is_empty());
    Some((rule_id.to_string(), reason))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use camino::Utf8PathBuf;

    use crate::cache::stable_hash;

    fn source_file(text: &str) -> SourceFile {
        SourceFile {
            package: "fixture".to_string(),
            path: Utf8PathBuf::from("src/lib.rs"),
            scanned_path: Utf8PathBuf::from("src/lib.rs"),
            relative_path: Utf8PathBuf::from("src/lib.rs"),
            module_path: Vec::new(),
            text: text.to_string(),
            syntax: Rc::new(syn::parse_str(text)),
            modules: Vec::new(),
            uses: Vec::new(),
            functions: Vec::new(),
            constants: Vec::new(),
            diagnostic_scopes: Vec::new(),
            server_ranges: Vec::new(),
            overlay_version: None,
            content_hash: stable_hash(text),
        }
    }

    #[test]
    fn parses_line_and_block_comment_suppressions() {
        let suppressions = parse_suppressions(&source_file(
            r#"
// web-doctor: ignore AXD7003 reason="accepted line"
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
    fn the_first_marker_wins_when_the_reason_mentions_another_tool() {
        for (tool, other) in [("axum-doctor", "web-doctor"), ("web-doctor", "axum-doctor")] {
            let reason = format!("see {other}: tracking issue");
            let file = source_file(&format!(r#"// {tool}: ignore AXD7003 reason="{reason}""#));
            let suppressions = parse_suppressions(&file);
            assert_eq!(suppressions.len(), 1);
            assert_eq!(suppressions[0].reason.as_deref(), Some(reason.as_str()));
        }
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
