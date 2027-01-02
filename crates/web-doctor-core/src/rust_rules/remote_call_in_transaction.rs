mod steps;

use std::collections::BTreeSet;

use proc_macro2::Span;

use self::steps::{functions, Function, Step};
use super::Source;
use crate::{
    Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity, SourceSpan,
};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Remote call inside a transaction",
        category: Category::Database,
        severity: Severity::Warn,
        confidence: Confidence::Medium,
        tags: &["database", "http-client"],
        explanation: "Reports HTTP and mail calls made while a database transaction is open.",
        remediation: "Make the remote call before `begin()` or after `commit()`.",
    }
}

/// Reports HTTP and mail calls between `begin()` and the end of the transaction.
/// `is_remote` identifies awaited helper calls that wait for another service.
#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    syntax: &syn::File,
    is_remote: impl Fn(&syn::ExprCall) -> bool,
) -> Vec<Diagnostic> {
    if !file.text.contains("begin") {
        return Vec::new();
    }
    functions(syntax, &is_remote)
        .iter()
        .flat_map(|function| {
            remote_calls(function)
                .into_iter()
                .map(move |call| (function, call))
        })
        .map(|(function, span)| {
            let start = span.start();
            let (line, column) = (start.line.max(1), start.column + 1);
            metadata
                .diagnostic_builder()
                .package(file.package)
                .span(SourceSpan::new(file.path, line, column))
                .message("This remote call keeps a database transaction open until it finishes.")
                .evidence("function", &function.name)
                .help(metadata.remediation)
                .fingerprint(format!(
                    "{}:{}:{}:{line}:{column}",
                    metadata.id, file.package, file.path
                ))
                .build()
        })
        .collect()
}

fn remote_calls(function: &Function) -> Vec<Span> {
    let mut calls = Vec::new();
    run(&function.steps, Some(BTreeSet::new()), &mut calls);
    calls
}

type Open = BTreeSet<String>;

fn run(steps: &[Step], mut open: Option<Open>, calls: &mut Vec<Span>) -> Option<Open> {
    for step in steps {
        let Some(current) = &mut open else { break };
        match step {
            Step::Begin(Some(name)) => {
                current.insert(name.clone());
            }
            Step::End(name) => {
                current.remove(name);
            }
            Step::RemoteCall(span) if !current.is_empty() => {
                if calls.iter().all(|call| call.start() != span.start()) {
                    calls.push(*span);
                }
            }
            Step::Exit => open = None,
            Step::Scope(body) => {
                let outer = current.clone();
                open = run(body, open, calls)
                    .map(|inner| inner.intersection(&outer).cloned().collect());
            }
            Step::Loop(body) => {
                run(body, Some(current.clone()), calls);
                close_ended(body, current);
            }
            Step::Branch(paths) => {
                let start = open.take();
                for path in paths {
                    open = match (open, run(path, start.clone(), calls)) {
                        (Some(left), Some(right)) => {
                            Some(left.intersection(&right).cloned().collect())
                        }
                        (left, right) => left.or(right),
                    };
                }
            }
            Step::Begin(None) | Step::RemoteCall(_) => {}
        }
    }
    open
}

fn close_ended(steps: &[Step], open: &mut Open) {
    for step in steps {
        match step {
            Step::End(name) => {
                open.remove(name);
            }
            Step::Branch(paths) => paths.iter().for_each(|path| close_ended(path, open)),
            Step::Loop(body) | Step::Scope(body) => close_ended(body, open),
            Step::Begin(_) | Step::RemoteCall(_) | Step::Exit => {}
        }
    }
}
