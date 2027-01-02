use std::cell::OnceCell;

use web_doctor_core::RuleSettings;

use crate::config::DoctorConfig;
use crate::framework::Framework;
use crate::functions::FunctionIndex;
use crate::model::{Project, SourceFile};
use crate::resolution::FunctionSymbolIndex;

/// What a [`Framework`] analyzes in one run.
///
/// All frameworks of a run share the indexes, which are built on first use.
#[derive(Clone, Copy)]
pub struct AnalysisContext<'p> {
    project: &'p Project,
    config: &'p DoctorConfig,
    settings: &'p RuleSettings<'p>,
    framework: &'static dyn Framework,
    active_frameworks: &'p [&'static dyn Framework],
    indexes: &'p Indexes<'p>,
}

#[derive(Default)]
pub(crate) struct Indexes<'p> {
    symbols: OnceCell<FunctionSymbolIndex>,
    functions: OnceCell<FunctionIndex<'p>>,
}

impl<'p> AnalysisContext<'p> {
    /// Creates one context for each framework in `active_frameworks`.
    pub(crate) fn for_each(
        active_frameworks: &'p [&'static dyn Framework],
        project: &'p Project,
        config: &'p DoctorConfig,
        settings: &'p RuleSettings<'p>,
        indexes: &'p Indexes<'p>,
    ) -> impl Iterator<Item = Self> {
        active_frameworks.iter().map(move |framework| Self {
            project,
            config,
            settings,
            framework: *framework,
            active_frameworks,
            indexes,
        })
    }

    pub(crate) const fn framework(&self) -> &'static dyn Framework {
        self.framework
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

    /// Reports whether the framework under analysis owns `package`.
    ///
    /// Each package has one owner, so that a check that needs no handlers reports it once: the
    /// first listed framework of the run that the package depends on, or else the first one.
    #[must_use]
    pub fn owns(&self, package: &str) -> bool {
        let package = self.project.workspace.package(package);
        let depends_on = |framework: &&&'static dyn Framework| {
            package.is_some_and(|package| package.depends_on(framework.dependency()))
        };
        self.active_frameworks
            .iter()
            .find(depends_on)
            .or(self.active_frameworks.first())
            .is_some_and(|owner| owner.dependency() == self.framework.dependency())
    }

    pub(crate) fn owned_files(&self) -> impl Iterator<Item = &'p SourceFile> + '_ {
        self.project
            .source_index
            .production_files()
            .filter(|file| self.owns(&file.package))
    }
}
