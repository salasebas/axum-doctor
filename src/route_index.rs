use crate::config::DoctorConfig;
use crate::model::{Confidence, HttpMethod, RouteIndex, RouteInfo, SourceIndex};

/// Build a basic Axum route index from source text.
#[must_use]
pub fn build_route_index(source_index: &mut SourceIndex, config: &DoctorConfig) -> RouteIndex {
    let mut routes = Vec::new();
    for file in &source_index.files {
        routes.extend(extract_routes(file, config));
    }

    for route in &routes {
        if let Some(handler_name) = &route.handler_name {
            for file in &mut source_index.files {
                if file.package == route.package {
                    for function in &mut file.functions {
                        if function.name == *handler_name {
                            function.is_handler = true;
                        }
                    }
                }
            }
        }
    }

    RouteIndex { routes }
}

fn extract_routes(file: &crate::model::SourceFile, config: &DoctorConfig) -> Vec<RouteInfo> {
    let mut routes = Vec::new();
    let text = &file.text;
    let mut search_offset = 0;

    while let Some(relative_index) = text[search_offset..].find(".route(") {
        let call_start = search_offset + relative_index;
        let args_start = call_start + ".route".len();
        let Some(arguments) = balanced_arguments(text, args_start) else {
            search_offset = call_start + ".route(".len();
            continue;
        };

        if let Some(path) = first_string_literal(&arguments) {
            let methods = method_calls(&arguments);
            let (line, column) = line_column(text, call_start);
            for (method, handler_name) in methods {
                let auth_markers = auth_markers(&arguments, config);
                routes.push(RouteInfo {
                    package: file.package.clone(),
                    method,
                    canonical_path: canonicalize_route(&path),
                    path: path.clone(),
                    handler_name,
                    span: file.span_at(line, column),
                    layers: Vec::new(),
                    auth_markers,
                    confidence: Confidence::High,
                });
            }
        }

        search_offset = call_start + ".route(".len();
    }

    routes
}

fn balanced_arguments(text: &str, open_paren_index: usize) -> Option<String> {
    if text.as_bytes().get(open_paren_index) != Some(&b'(') {
        return None;
    }

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut start = None;

    for (index, character) in text[open_paren_index..].char_indices() {
        let absolute_index = open_paren_index + index;
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }

        match character {
            '"' => in_string = true,
            '(' => {
                depth += 1;
                if depth == 1 {
                    start = Some(absolute_index + 1);
                }
            }
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let start = start?;
                    return Some(text[start..absolute_index].to_string());
                }
            }
            _ => {}
        }
    }

    None
}

fn first_string_literal(text: &str) -> Option<String> {
    let mut in_string = false;
    let mut escaped = false;
    let mut start = 0usize;
    for (index, character) in text.char_indices() {
        if !in_string && character == '"' {
            in_string = true;
            start = index + 1;
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                return Some(text[start..index].to_string());
            }
        }
    }
    None
}

fn method_calls(arguments: &str) -> Vec<(HttpMethod, Option<String>)> {
    let methods = [
        ("get", HttpMethod::Get),
        ("post", HttpMethod::Post),
        ("put", HttpMethod::Put),
        ("patch", HttpMethod::Patch),
        ("delete", HttpMethod::Delete),
        ("head", HttpMethod::Head),
        ("options", HttpMethod::Options),
        ("trace", HttpMethod::Trace),
        ("any", HttpMethod::Any),
    ];
    let mut calls = Vec::new();

    for (name, method) in methods {
        let needle = format!("{name}(");
        let dotted = format!(".{name}(");
        for index in find_method_indexes(arguments, &needle, &dotted) {
            calls.push((method, handler_name_after(arguments, index + needle.len())));
        }
    }

    if calls.is_empty() {
        calls.push((HttpMethod::Any, None));
    }

    calls.sort_by_key(|(method, handler)| (*method, handler.clone()));
    calls.dedup();
    calls
}

fn find_method_indexes(arguments: &str, needle: &str, dotted: &str) -> Vec<usize> {
    let mut indexes = Vec::new();
    let mut offset = 0;
    while let Some(relative) = arguments[offset..].find(needle) {
        let index = offset + relative;
        let valid_prefix = index == 0
            || arguments[..index]
                .chars()
                .last()
                .map(|character| character == '.' || character == ' ' || character == ',')
                .unwrap_or(false);
        if valid_prefix || arguments[index..].starts_with(dotted) {
            indexes.push(index);
        }
        offset = index + needle.len();
    }
    indexes
}

fn handler_name_after(arguments: &str, start: usize) -> Option<String> {
    let rest = arguments[start..].trim_start();
    let name = rest
        .chars()
        .take_while(|character| {
            character.is_ascii_alphanumeric() || *character == '_' || *character == ':'
        })
        .collect::<String>();
    (!name.is_empty()).then_some(name.trim_start_matches("crate::").to_string())
}

fn auth_markers(arguments: &str, config: &DoctorConfig) -> Vec<String> {
    config
        .detect
        .auth_extractors
        .iter()
        .chain(config.detect.auth_middleware.iter())
        .filter(|marker| arguments.contains(marker.as_str()))
        .cloned()
        .collect()
}

/// Canonicalize an Axum route path for duplicate detection.
#[must_use]
pub fn canonicalize_route(path: &str) -> String {
    let mut normalized = String::new();
    let mut previous_slash = false;
    for character in path.chars() {
        if character == '/' {
            if !previous_slash {
                normalized.push(character);
            }
            previous_slash = true;
        } else {
            normalized.push(character);
            previous_slash = false;
        }
    }

    if normalized.is_empty() {
        normalized.push('/');
    }

    normalized
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                if segment.starts_with("{*") {
                    "{*}".to_string()
                } else {
                    "{}".to_string()
                }
            } else if segment.starts_with(':') {
                "{}".to_string()
            } else if segment.starts_with('*') {
                "{*}".to_string()
            } else {
                segment.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn line_column(text: &str, byte_index: usize) -> (usize, usize) {
    let prefix = &text[..byte_index];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let column = prefix
        .rfind('\n')
        .map_or(byte_index + 1, |newline| byte_index.saturating_sub(newline));
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::canonicalize_route;

    #[test]
    fn canonicalizes_named_captures() {
        assert_eq!(canonicalize_route("/users/{id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/{user_id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/:id"), "/users/{}");
        assert_eq!(canonicalize_route("/files/{*path}"), "/files/{*}");
        assert_eq!(canonicalize_route("/files/*path"), "/files/{*}");
    }
}
