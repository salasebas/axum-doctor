//! Blocking calls that hold an async worker while a handler runs.

use std::collections::BTreeSet;

use web_doctor_core::{Category, Confidence, Diagnostic, RuleMetadataSpec, Severity};

use crate::catalog::RuleMetadata;
use crate::context::AnalysisContext;
use crate::functions::{blocking_calls, BlockingWork};
use crate::source_index::source_range;

#[must_use]
pub const fn spec(id: &'static str, remediation: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Blocking work on an async worker",
        category: Category::Runtime,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["runtime", "performance"],
        explanation: "Password hashing, child processes, thread sleeps and blocking HTTP calls in a handler hold a Tokio worker, which delays unrelated requests.",
        remediation,
    }
}

/// Reports the blocking calls that handlers reach.
///
/// `offload` names the function that runs blocking work on another thread. `handlers` returns
/// positions in [`AnalysisContext::functions`]. It is called only when the source can hold such
/// a call.
#[must_use]
pub fn check<'a>(
    metadata: &RuleMetadata,
    context: AnalysisContext<'_>,
    offload: &str,
    handlers: impl FnOnce() -> &'a BTreeSet<usize>,
) -> Vec<Diagnostic> {
    blocking_calls(context, handlers)
        .into_iter()
        .map(|call| {
            metadata
                .diagnostic_builder()
                .package(call.file.package.clone())
                .range(source_range(call.file, call.span))
                .message(format!(
                    "{} blocks a Tokio worker. The handler `{}` reaches this call.",
                    call.work.description(),
                    call.handler
                ))
                .help(help(call.work, offload))
                .evidence("handler", call.handler)
                .build()
        })
        .collect()
}

fn help(work: BlockingWork, offload: &str) -> String {
    match work {
        BlockingWork::PasswordHash => format!("Run the hash inside `{offload}`."),
        BlockingWork::ChildProcess => {
            "Use `tokio::process::Command` and await the result.".to_owned()
        }
        BlockingWork::ThreadSleep => "Use `tokio::time::sleep(...).await`.".to_owned(),
        BlockingWork::HttpRequest => "Use the async `reqwest::Client`.".to_owned(),
    }
}
