use web_doctor_core::RuleMetadataSpec;
use web_doctor_engine::config::DoctorConfig;

use crate::rules::RuleProject;

pub(crate) use web_doctor_engine::{RuleExecutionMode, RuleMetadata};

pub(crate) type RuleContext<'a, 'p> =
    web_doctor_core::RuleContext<'a, RuleProject<'p>, DoctorConfig>;
pub(crate) type RuleCheck<'p> =
    web_doctor_core::RuleCheck<RuleProject<'p>, DoctorConfig, RuleExecutionMode>;
pub(crate) type RuleDefinition<'p> =
    web_doctor_core::RuleDefinition<RuleProject<'p>, DoctorConfig, RuleExecutionMode>;
pub(crate) type RuleRegistry<'p> =
    web_doctor_core::RuleRegistry<RuleProject<'p>, DoctorConfig, RuleExecutionMode>;

const DOCS_REPOSITORY_ROOT: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/crates/axum-doctor"
);

pub(crate) const fn built_in_metadata(
    spec: RuleMetadataSpec,
    execution_mode: RuleExecutionMode,
) -> RuleMetadata {
    RuleMetadata::built_in(spec, execution_mode, DOCS_REPOSITORY_ROOT)
}
