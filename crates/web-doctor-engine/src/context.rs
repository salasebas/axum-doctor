use std::cell::OnceCell;

use web_doctor_core::RuleSettings;

use crate::config::DoctorConfig;
use crate::functions::FunctionIndex;
use crate::model::Project;
use crate::resolution::FunctionSymbolIndex;

/// What a [`Framework`](crate::Framework) analyzes in one run.
///
/// All frameworks of a run share the indexes, which are built on first use.
#[derive(Clone, Copy)]
pub struct AnalysisContext<'p> {
    project: &'p Project,
    config: &'p DoctorConfig,
    settings: &'p RuleSettings<'p>,
    indexes: &'p Indexes<'p>,
}

#[derive(Default)]
pub(crate) struct Indexes<'p> {
    symbols: OnceCell<FunctionSymbolIndex>,
    functions: OnceCell<FunctionIndex<'p>>,
}

impl<'p> AnalysisContext<'p> {
    pub(crate) const fn new(
        project: &'p Project,
        config: &'p DoctorConfig,
        settings: &'p RuleSettings<'p>,
        indexes: &'p Indexes<'p>,
    ) -> Self {
        Self {
            project,
            config,
            settings,
            indexes,
        }
    }

    #[must_use]
    pub const fn project(&self) -> &'p Project {
        self.project
    }

    #[must_use]
    pub const fn config(&self) -> &'p DoctorConfig {
        self.config
    }

    /// The rules to run. Skip a rule that these settings turn off.
    #[must_use]
    pub const fn settings(&self) -> &'p RuleSettings<'p> {
        self.settings
    }

    /// The names that modules declare and import, for resolving paths to functions.
    #[must_use]
    pub fn symbols(&self) -> &'p FunctionSymbolIndex {
        self.indexes.symbols.get_or_init(|| {
            FunctionSymbolIndex::new(&self.project.source_index, &self.project.workspace)
        })
    }

    /// The functions and methods with their bodies, for following calls.
    #[must_use]
    pub fn functions(&self) -> &'p FunctionIndex<'p> {
        self.indexes
            .functions
            .get_or_init(|| FunctionIndex::new(self.project, self.symbols()))
    }
}
