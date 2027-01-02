use crate::model::{Category, Confidence, Diagnostic, Severity};
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::{base, handler_body_rule, source_range, RuleSpec};
use super::inbound::blocking_calls;

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![
        handler_body_rule(
            RuleSpec {
                id: "AXD1005",
                title: "Blocking work on an async worker",
                category: Category::Runtime,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["runtime", "performance"],
                explanation: "Password hashing, child processes, thread sleeps and blocking HTTP calls in a handler hold a Tokio worker, which delays unrelated requests.",
                remediation: "Move the blocking work into `tokio::task::spawn_blocking`, or use an async API.",
            },
            check_blocking_calls,
        )
        .opt_in(),
    ]
}

fn check_blocking_calls(context: &RuleContext<'_, '_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    blocking_calls(context.project)
        .into_iter()
        .map(|call| {
            base(metadata)
                .package(call.file.package.clone())
                .range(source_range(call.file, call.span))
                .message(format!(
                    "{} blocks a Tokio worker. The handler `{}` reaches this call.",
                    call.work.description(),
                    call.handler
                ))
                .help(call.work.help())
                .evidence("handler", call.handler)
                .build()
        })
        .collect()
}
