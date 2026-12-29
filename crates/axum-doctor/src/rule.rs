use crate::config::DoctorConfig;
use crate::model::ProjectSnapshot;

pub(crate) use web_doctor_core::RuleMetadataSpec;

pub(crate) type RuleMetadata = web_doctor_core::RuleMetadata<RuleExecutionMode>;
pub(crate) type RuleContext<'a> = web_doctor_core::RuleContext<'a, ProjectSnapshot, DoctorConfig>;
pub(crate) type RuleCheck =
    web_doctor_core::RuleCheck<ProjectSnapshot, DoctorConfig, RuleExecutionMode>;
pub(crate) type RuleDefinition =
    web_doctor_core::RuleDefinition<ProjectSnapshot, DoctorConfig, RuleExecutionMode>;
pub(crate) type RuleRegistry =
    web_doctor_core::RuleRegistry<ProjectSnapshot, DoctorConfig, RuleExecutionMode>;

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

/// Static fact layer a rule is expected to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleExecutionMode {
    Workspace,
    WorkspaceFileScan,
    DependencyGraph,
    DiagnosticPipeline,
    SourceFileScan,
    RouteIndex,
    RouteTree,
    HandlerBody,
}

impl std::fmt::Display for RuleExecutionMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl RuleExecutionMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::WorkspaceFileScan => "workspace-file-scan",
            Self::DependencyGraph => "dependency-graph",
            Self::DiagnosticPipeline => "diagnostic-pipeline",
            Self::SourceFileScan => "source-file-scan",
            Self::RouteIndex => "route-index",
            Self::RouteTree => "route-tree",
            Self::HandlerBody => "handler-body",
        }
    }
}
