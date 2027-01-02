use std::collections::{BTreeMap, BTreeSet, HashMap};

use camino::Utf8PathBuf;
use proc_macro2::LineColumn;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprMethodCall, FnArg, Macro, Path, Stmt};
use web_doctor_engine::functions::Function;
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{App, Presence, Service, Unresolved};

use super::evaluate::{creates_app, Argument, Evaluator, Outcome};
use super::sources::Sources;
use super::values::{Group, Value};

type Site<'a> = (&'a camino::Utf8Path, LineColumn);

pub(super) struct Found<'a> {
    pub(super) apps: Vec<App<'a>>,
    pub(super) detached: Vec<App<'a>>,
    pub(super) handlers: BTreeSet<usize>,
}

pub(super) fn find<'a>(sources: &'a Sources<'a>) -> Found<'a> {
    let sites = CallSites::new(sources);
    let mut roots = Roots {
        sources,
        evaluator: Evaluator::new(sources),
        sites: &sites,
        visited: BTreeSet::new(),
    };
    roots.evaluator.calls.lead_to_app = sites.creators.clone();
    let apps = roots.apps();
    let detached = roots.detached();
    let mut handlers = roots.evaluator.handlers;
    handlers.extend(sources.functions_with_attributes());
    Found {
        apps,
        detached,
        handlers,
    }
}

struct Roots<'a, 's> {
    sources: &'a Sources<'a>,
    evaluator: Evaluator<'a>,
    sites: &'s CallSites<'a>,
    visited: BTreeSet<Site<'a>>,
}

impl<'a> Roots<'a, '_> {
    fn apps(&mut self) -> Vec<App<'a>> {
        let mut known = KnownApps::default();
        for &creator in &self.sites.creators {
            for app in self.apps_from(creator, &mut BTreeSet::from([creator])) {
                known.add(app.into_app(), self.sources);
            }
        }
        known.apps
    }

    fn apps_from(&mut self, creator: usize, seen: &mut BTreeSet<usize>) -> Vec<Group<'a>> {
        let (outcome, value, _) = self.run(creator);
        let mut apps: Vec<Group<'a>> = outcome.apps.into_values().collect();
        if !outcome.depends_on_parameter && !value.holds_app() {
            return apps;
        }
        let mut found = Vec::new();
        for caller in self.sites.callers(self.sources, creator) {
            if seen.insert(caller) {
                self.evaluator.calls.lead_to_app.insert(caller);
                found.extend(self.apps_from(caller, seen));
            }
        }
        apps.retain(|app| !found.iter().any(|other| other.span == app.span));
        found.extend(apps);
        found
    }

    fn run(&mut self, function: usize) -> (Outcome<'a>, Value<'a>, Vec<Group<'a>>) {
        let (value, configs) = self.evaluator.run_root(function);
        self.evaluator.record_apps(&value);
        let outcome = std::mem::take(&mut self.evaluator.outcome);
        let functions = &self.sources.functions.functions;
        self.visited
            .extend(outcome.visited.iter().map(|id| functions[*id].site()));
        (outcome, value, configs)
    }

    fn detached(&mut self) -> Vec<App<'a>> {
        let mut found: Vec<(Site<'a>, App<'a>)> = Vec::new();
        for (id, function) in self.sources.functions.functions.iter().enumerate() {
            let site = function.site();
            if self.visited.contains(&site) || !self.registers(id, function) {
                continue;
            }
            let visited_before = std::mem::take(&mut self.visited);
            let registered = self.registrations_of(id, function);
            found.retain(|(other, _)| !self.visited.contains(other));
            self.visited.extend(visited_before);
            if let Some(registered) = registered {
                found.push((site, registered));
            }
        }
        found.into_iter().map(|(_, app)| app).collect()
    }

    fn registers(&mut self, id: usize, function: &Function<'_>) -> bool {
        let paths = self.sources;
        paths.is_supported(&function.file.package)
            && !is_test(function)
            && (function.signature.inputs.iter().any(|input| match input {
                FnArg::Typed(input) => paths.is_config(function, &input.ty),
                FnArg::Receiver(_) => false,
            }) || self.evaluator.returns_builder(id))
    }

    fn registrations_of(&mut self, id: usize, function: &'a Function<'a>) -> Option<App<'a>> {
        let (_, value, configs) = self.run(id);
        let name = function.signature.ident.span();
        self.evaluator.function = id;
        let config = self.evaluator.add_config(name);
        let value = value.into_success();
        if let (true, Some(syntax)) = (registers_itself(&value), last_expression(function)) {
            if let Value::Closure(_) = value {
                let argument = Argument {
                    syntax,
                    value: Value::Config(config),
                    presence: Presence::Always,
                };
                self.evaluator.call_value(value, vec![argument], syntax);
            } else {
                for service in self.evaluator.services(value, syntax) {
                    self.evaluator.add_service(
                        &mut Value::Config(config),
                        service,
                        Presence::Always,
                    );
                }
            }
        }
        let mut registered = self.evaluator.state.configs.pop()?;
        for config in configs {
            registered.absorb(config);
        }
        self.run_finished();
        (!registered.is_empty()).then(|| registered.into_app())
    }

    fn run_finished(&mut self) {
        let outcome = std::mem::take(&mut self.evaluator.outcome);
        let functions = &self.sources.functions.functions;
        self.visited
            .extend(outcome.visited.iter().map(|id| functions[*id].site()));
    }
}

fn registers_itself(value: &Value<'_>) -> bool {
    match value {
        Value::Closure(_) | Value::Scope(_) | Value::Resource(_) | Value::Service(_) => true,
        Value::List(values) => values.iter().any(|(_, value)| registers_itself(value)),
        Value::OneOf(values) => values.iter().any(registers_itself),
        _ => false,
    }
}

fn last_expression<'a>(function: &Function<'a>) -> Option<&'a Expr> {
    function
        .block
        .stmts
        .iter()
        .rev()
        .find_map(|statement| match statement {
            Stmt::Expr(expr, _) => Some(expr),
            Stmt::Local(local) => local.init.as_ref().map(|init| init.expr.as_ref()),
            Stmt::Item(_) | Stmt::Macro(_) => None,
        })
}

fn is_test(function: &Function<'_>) -> bool {
    function
        .attributes
        .iter()
        .any(|attribute| last_segment(attribute.path()) == "test")
}

#[derive(Default)]
struct KnownApps<'a> {
    apps: Vec<App<'a>>,
    of_place: HashMap<(Utf8PathBuf, usize, usize), Vec<Candidate<'a>>>,
}

struct Candidate<'a> {
    position: usize,
    app: App<'a>,
    given_away: Option<Unresolved>,
}

impl<'a> KnownApps<'a> {
    fn add(&mut self, app: App<'a>, sources: &Sources<'a>) {
        let mut normal = app.clone();
        normal.visit_functions(&mut |id| *id = sources.first_at_site(*id));
        let last = normal.services.pop();
        let given_away = match last {
            Some(Service::Unresolved(unresolved)) => Some(unresolved),
            last => {
                normal.services.extend(last);
                None
            }
        };
        let place = (app.span.file.clone(), app.span.line, app.span.column);
        let known = self.of_place.entry(place).or_default();
        let same = known.iter_mut().find(|known| {
            let both = known.given_away.as_ref().zip(given_away.as_ref());
            known.app == normal && both.is_none_or(|(left, right)| left == right)
        });
        match same {
            Some(same) if same.given_away.is_none() && given_away.is_some() => {
                same.given_away = given_away;
                self.apps[same.position] = app;
            }
            Some(_) => {}
            None => {
                known.push(Candidate {
                    position: self.apps.len(),
                    app: normal,
                    given_away,
                });
                self.apps.push(app);
            }
        }
    }
}

struct CallSites<'a> {
    creators: BTreeSet<usize>,
    callers: BTreeMap<String, Vec<(usize, Called<'a>)>>,
}

#[derive(Clone, Copy)]
enum Called<'a> {
    Path(&'a Path),
    Method,
}

impl<'a> CallSites<'a> {
    fn new(sources: &'a Sources<'a>) -> Self {
        let mut sites = Self {
            creators: BTreeSet::new(),
            callers: BTreeMap::new(),
        };
        for (id, function) in sources.functions.functions.iter().enumerate() {
            if !sources.is_supported(&function.file.package) || is_test(function) {
                continue;
            }
            let mut visitor = CallVisitor {
                sources,
                function,
                id,
                sites: &mut sites,
            };
            visitor.visit_block(function.block);
        }
        sites
    }

    fn callers(&self, sources: &Sources<'_>, callee: usize) -> BTreeSet<usize> {
        let index = sources.functions;
        let callee_function = &index.functions[callee];
        let name = callee_function.signature.ident.to_string();
        let has_receiver = callee_function.signature.receiver().is_some();
        self.callers
            .get(&name)
            .into_iter()
            .flatten()
            .filter(|(caller, called)| match called {
                Called::Path(path) => sources
                    .resolve(*caller, path)
                    .is_ok_and(|functions| functions.contains(&callee)),
                Called::Method => has_receiver,
            })
            .map(|(caller, _)| *caller)
            .collect()
    }
}

struct CallVisitor<'a, 's> {
    sources: &'a Sources<'a>,
    function: &'a Function<'a>,
    id: usize,
    sites: &'s mut CallSites<'a>,
}

impl CallVisitor<'_, '_> {
    fn is_production(&self, node: &impl syn::spanned::Spanned) -> bool {
        !self.function.file.test_code.contains_node(node)
    }
}

impl<'a> Visit<'a> for CallVisitor<'a, '_> {
    fn visit_item(&mut self, _: &'a syn::Item) {}

    fn visit_macro(&mut self, call: &'a Macro) {
        if self.is_production(&call.path)
            && creates_app(self.sources, self.function, call.tokens.clone())
        {
            self.sites.creators.insert(self.id);
        }
    }

    fn visit_expr_call(&mut self, call: &'a ExprCall) {
        if let Expr::Path(function) = ungrouped_expression(&call.func) {
            let path = &function.path;
            if self.sources.creates_app(self.function, path) && self.is_production(path) {
                self.sites.creators.insert(self.id);
            }
            self.sites
                .callers
                .entry(last_segment(path))
                .or_default()
                .push((self.id, Called::Path(path)));
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'a ExprMethodCall) {
        self.sites
            .callers
            .entry(call.method.to_string())
            .or_default()
            .push((self.id, Called::Method));
        visit::visit_expr_method_call(self, call);
    }
}
