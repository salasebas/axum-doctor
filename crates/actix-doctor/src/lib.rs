#![doc = include_str!("../README.md")]

use web_doctor_core::{Category, Confidence, Diagnostic, Severity};

mod framework;
mod route_index;
#[allow(dead_code, reason = "the rules of the next step of #154 read the rest")]
mod routing;
#[cfg(test)]
mod soundness;

pub use framework::ActixWeb;

const RULE_ID: &str = "ACT2001";

/// Warns about the first `:name` segment in an Actix Web route.
///
/// Skips routes with custom regular expressions, which can span multiple segments.
#[must_use]
pub fn check_route(path: &str) -> Option<Diagnostic> {
    let has_custom_regex = path
        .split('}')
        .filter_map(|part| part.split_once('{'))
        .any(|(_, capture)| capture.contains(':'));
    if has_custom_regex {
        return None;
    }

    let name = path
        .split('/')
        .filter_map(|segment| segment.strip_prefix(':'))
        .find(|name| is_identifier(name))?;

    Some(
        Diagnostic::builder(
            RULE_ID,
            "Possible colon-style parameter in an Actix Web route",
            Category::Router,
            Severity::Warn,
        )
        .confidence(Confidence::Medium)
        .message(format!(
            "Actix Web matches `:{name}` literally in `{path}`."
        ))
        .help(format!("Use `{{{name}}}` to capture the segment."))
        .docs_url("https://actix.rs/docs/url-dispatch/")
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
