use web_doctor_core::Diagnostic;
use web_doctor_engine::checks::panic_abort;

use crate::route_index::serve_calls;
use crate::rule::{RuleContext, RuleDefinition, RuleMetadata};

use super::helpers::workspace_rule;

pub(super) fn rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![workspace_rule(panic_abort::spec("AXD11004"), check_panic_abort).opt_in()]
}

fn check_panic_abort(context: &RuleContext<'_, '_>, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    panic_abort::check(metadata, context.project, |file| {
        !serve_calls(file).is_empty()
    })
}
