mod bindings;
mod calls;
mod changes;
mod describe;
mod evaluate;
mod flow;
mod functions;
mod loops;
mod macros;
mod methods;
mod models;
mod names;
mod ordered;
mod paths;
mod patterns;
mod register;
mod roots;
mod sources;
mod types;
mod unmodelled;
mod values;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use web_doctor_engine::functions::FunctionIndex;
use web_doctor_engine::resolution::{FunctionSymbolKey, Handlers};

use crate::routing::services::App;

pub(crate) use self::sources::Sources;

pub(crate) struct RouteIndex<'a> {
    pub(crate) apps: Vec<App<'a>>,
    pub(crate) detached: Vec<App<'a>>,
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
