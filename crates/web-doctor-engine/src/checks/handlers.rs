//! Calls that a request handler should not make.

use std::collections::BTreeSet;

use web_doctor_core::rust_rules::{remote_call_in_transaction, HandlerRule};
use web_doctor_core::Diagnostic;

use crate::catalog::RuleMetadata;
use crate::context::AnalysisContext;
use crate::functions::{request_functions, RemoteCalls};
use crate::model::{Project, SourceFile};
use crate::resolution::Handlers;

/// Runs `rule` in the body of each handler.
#[must_use]
pub fn check(
    metadata: &RuleMetadata,
    project: &Project,
    handlers: &Handlers,
    rule: HandlerRule,
    message: &str,
    help: &str,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for file in project.source_index.production_files() {
        let Some((source, syntax)) = file.parsed_source() else {
            continue;
        };
        let ranges = handlers
            .in_file(file)
            .map(|function| function.range.clone())
            .collect::<Vec<_>>();
        if !ranges.is_empty() {
            diagnostics.extend(rule.check(metadata, source, syntax, &ranges, message, help));
        }
    }
    diagnostics
}

/// Reports HTTP clients that handlers and the functions they call create.
///
/// `handlers` returns positions in [`AnalysisContext::functions`]. It is called only when the
/// source names `reqwest`.
#[must_use]
pub fn check_http_clients<'a>(
    metadata: &RuleMetadata,
    context: AnalysisContext<'_>,
    help: &str,
    handlers: impl FnOnce() -> &'a BTreeSet<usize>,
) -> Vec<Diagnostic> {
    let uses_reqwest = context
        .project()
        .source_index
        .production_files()
        .any(|file| file.text.contains("reqwest"));
    if !uses_reqwest {
        return Vec::new();
    }
    let mut functions = request_functions(context.functions(), handlers());
    functions
        .sort_by_key(|function| (&function.file.path, function.file.view, function.is_handler));
    functions
        .chunk_by(|left, right| {
            (&left.file.path, left.file.view, left.is_handler)
                == (&right.file.path, right.file.view, right.is_handler)
        })
        .filter_map(|group| {
            let (source, syntax) = group[0].file.parsed_source()?;
            let ranges = group
                .iter()
                .map(|function| function.range.clone())
                .collect::<Vec<_>>();
            let message = if group[0].is_handler {
                "Creating a `reqwest::Client` per request prevents connection reuse."
            } else {
                "A handler calls this function, which creates a new `reqwest::Client` each time. That prevents connection reuse."
            };
            Some(HandlerRule::HttpClient.check(metadata, source, syntax, &ranges, message, help))
        })
        .flatten()
        .collect()
}

/// Reports HTTP and mail calls made while a database transaction is open.
///
/// It looks at the packages that the framework [owns](AnalysisContext::owns).
#[must_use]
pub fn check_transactions(
    metadata: &RuleMetadata,
    context: AnalysisContext<'_>,
) -> Vec<Diagnostic> {
    let remote_calls = RemoteCalls::find(context.functions());
    context
        .owned_files()
        .filter_map(SourceFile::parsed_source)
        .flat_map(|(file, syntax)| {
            remote_call_in_transaction::check(metadata, file, syntax, |call| {
                remote_calls.contains(file.path, call)
            })
        })
        .collect()
}
