#![doc = include_str!("../README.md")]

use web_doctor_core::{Category, Confidence, Diagnostic, Severity};

const RULE_ID: &str = "LRV2001";

/// Reports a required segment after a whole optional parameter in a Laravel Rust route.
#[must_use]
pub fn check_route(path: &str) -> Option<Diagnostic> {
    let mut segments = path.split('/').filter(|segment| !segment.is_empty());
    let optional = segments.find(|segment| is_optional(segment))?;
    let required = segments.find(|segment| !is_optional(segment))?;

    Some(
        Diagnostic::builder(
            RULE_ID,
            "Required segment after an optional Laravel Rust parameter",
            Category::Router,
            Severity::Error,
        )
        .confidence(Confidence::High)
        .message(format!(
            "Required segment `{required}` follows `{optional}` in `{path}`."
        ))
        .help("Move all required segments before the optional parameters.")
        .docs_url("https://laravel.com/rust/docs/main/routing")
        .fingerprint(format!("{RULE_ID}:{path}"))
        .build(),
    )
}

fn is_optional(segment: &str) -> bool {
    segment
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix("?}"))
        .is_some_and(|name| !name.is_empty() && !name.contains(['{', '}', '*', '?']))
}
