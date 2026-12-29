#![doc = include_str!("../README.md")]

use web_doctor_core::{Category, Confidence, Diagnostic, Severity};

const RULE_ID: &str = "WRP2001";

/// Reports an error if passing `segment` to `warp::path` would panic.
#[must_use]
pub fn check_path_segment(segment: &str) -> Option<Diagnostic> {
    let help = if segment.trim_matches('/').is_empty() {
        "Use `warp::path::end()` to match the end of a path."
    } else if segment.contains('/') {
        "Remove surrounding slashes and combine one `warp::path` filter per segment with `.and()`."
    } else {
        return None;
    };

    Some(
        Diagnostic::builder(
            RULE_ID,
            "Invalid exact Warp path segment",
            Category::Router,
            Severity::Error,
        )
        .confidence(Confidence::High)
        .message(format!(
            "`warp::path({segment:?})` panics because it requires one nonempty segment without slashes."
        ))
        .help(help)
        .docs_url("https://docs.rs/warp/latest/warp/filters/path/fn.path.html")
        .fingerprint(format!("{RULE_ID}:{segment}"))
        .build(),
    )
}
