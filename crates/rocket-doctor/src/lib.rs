#![doc = include_str!("../README.md")]

use web_doctor_core::{Category, Confidence, Diagnostic, Severity};

const RULE_ID: &str = "RKT2001";

/// Warns about the first `{name}` segment in a Rocket route, ignoring the query.
#[must_use]
pub fn check_route(path: &str) -> Option<Diagnostic> {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let name = path
        .split('/')
        .filter_map(|segment| segment.strip_prefix('{')?.strip_suffix('}'))
        .find(|name| is_identifier(name))?;

    Some(
        Diagnostic::builder(
            RULE_ID,
            "Possible brace-style parameter in a Rocket route",
            Category::Router,
            Severity::Warn,
        )
        .confidence(Confidence::Medium)
        .message(format!("Rocket does not capture `{{{name}}}` in `{path}`."))
        .help(format!("Use `<{name}>` to capture the segment."))
        .docs_url("https://rocket.rs/guide/v0.5/requests/")
        .fingerprint(format!("{RULE_ID}:{path}"))
        .build(),
    )
}

fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
