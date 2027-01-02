mod body_reads;
mod requests;
mod response_status;

use crate::rule::RuleDefinition;

use super::helpers::source_file_scan_rule;

pub(super) fn response_rules<'p>() -> Vec<RuleDefinition<'p>> {
    vec![source_file_scan_rule(response_status::SPEC, response_status::check).opt_in()]
}
