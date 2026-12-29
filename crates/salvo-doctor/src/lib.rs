#![doc = include_str!("../README.md")]

use web_doctor_core::{Category, Confidence, Diagnostic, Severity};

const RULE_ID: &str = "SLV2001";

/// Reports a whole wildcard segment before the end of a Salvo route.
///
/// Skips routes with custom regular expressions, which can contain slashes.
#[must_use]
pub fn check_route(path: &str) -> Option<Diagnostic> {
    let has_custom_regex = path
        .split('}')
        .filter_map(|part| part.split_once('{'))
        .any(|(_, capture)| capture.contains('|'));
    if has_custom_regex {
        return None;
    }

    let mut segments = path.split('/').filter(|segment| !segment.is_empty());
    segments.next_back()?;
    let wildcard = segments.find(|segment| is_wildcard(segment))?;

    Some(
        Diagnostic::builder(
            RULE_ID,
            "Wildcard before the end of a Salvo route",
            Category::Router,
            Severity::Error,
        )
        .confidence(Confidence::High)
        .message(format!(
            "Salvo requires `{wildcard}` to be the last segment in `{path}`."
        ))
        .help(format!("Move `{wildcard}` to the end of the route."))
        .docs_url("https://salvo.rs/guide/concepts/router.html")
        .fingerprint(format!("{RULE_ID}:{path}"))
        .build(),
    )
}

fn is_wildcard(segment: &str) -> bool {
    segment
        .strip_prefix("{*")
        .and_then(|rest| rest.strip_prefix(['*', '+', '?']))
        .and_then(|rest| rest.strip_suffix('}'))
        .is_some_and(|name| !name.contains(['{', '}']))
}
