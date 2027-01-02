//! Finds the routes and handlers of every Actix Web app in a project.

mod bindings;
mod calls;
mod describe;
mod evaluate;
mod functions;
mod macros;
mod names;
mod paths;
mod register;
mod roots;
mod sources;
mod values;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use web_doctor_engine::functions::FunctionIndex;
use web_doctor_engine::resolution::{FunctionSymbolKey, Handlers};

use crate::routing::services::App;

pub(crate) use self::sources::Sources;

/// What the apps of a project register, in the order Actix tries it.
pub(crate) struct RouteIndex<'a> {
    /// One tree for each `App::new()`, or several when its callers register different services.
    pub(crate) apps: Vec<App<'a>>,
    /// Registrations of functions that no app in the scan reaches. Their prefix is not known, and
    /// neither is what an app registers before them.
    pub(crate) detached: Vec<App<'a>>,
    /// Functions that answer requests, as positions in `FunctionIndex::functions`.
    #[allow(dead_code, reason = "the rules of the next step of #154 read it")]
    pub(crate) handlers: BTreeSet<usize>,
}

impl<'a> RouteIndex<'a> {
    pub(crate) fn new(sources: &'a Sources<'a>) -> Self {
        let found = roots::find(sources);
        Self {
            apps: found.apps,
            detached: found.detached,
            handlers: found.handlers,
        }
    }

    pub(crate) fn count_routes(&self) -> usize {
        self.apps
            .iter()
            .chain(&self.detached)
            .map(describe::count_routes)
            .sum()
    }

    /// The handlers that are free functions, for checks that take [`Handlers`].
    #[allow(dead_code, reason = "the rules of the next step of #154 call it")]
    pub(crate) fn free_handlers(&self, functions: &FunctionIndex<'_>) -> Handlers {
        self.handlers
            .iter()
            .map(|id| &functions.functions[*id])
            .filter(|function| function.owner.is_none())
            .map(|function| FunctionSymbolKey::new(function.file, function.range.start))
            .collect()
    }

    pub(crate) fn describe(&self, sources: &Sources<'_>) -> String {
        describe::index(sources, self)
    }
}
