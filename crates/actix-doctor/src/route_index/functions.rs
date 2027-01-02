use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use syn::{Block, Expr, ExprCall, FnArg, Pat, Path, ReturnType, Type};
use web_doctor_core::rust_rules::{is_conditional, is_test_only};
use web_doctor_engine::functions::Function;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{Cause, Presence, Service, Unresolved};

use super::bindings::{join_configs, Binding};
use super::changes::plain_variable;
use super::evaluate::{Argument, Evaluator};
use super::models::{call_model, CallModel};
use super::names::Namespace;
use super::ordered::Ordered;
use super::types::TypeKey;
use super::unmodelled::Gap;
use super::values::{Closure, Group, Unknown, Value};

const MAX_DEPTH: usize = 48;
const MAX_CALLS: usize = 20_000;
const MAX_CALLS_IN_SCAN: usize = 40_000;

#[derive(Default)]
pub(super) struct Calls {
    active: Vec<usize>,
    depth: usize,
    count: usize,
    count_in_scan: usize,
    builds: BTreeMap<usize, bool>,
    pub(super) lead_to_app: BTreeSet<usize>,
}

impl Calls {
    pub(super) fn reset(&mut self) {
        self.count = 0;
    }

    pub(super) fn is_exhausted(&self) -> bool {
        self.depth >= MAX_DEPTH
            || self.count >= MAX_CALLS
            || self.count_in_scan >= MAX_CALLS_IN_SCAN
    }
}

pub(super) enum Callee<'c, 'a> {
    Function(usize),
    Closure(&'c Closure<'a>),
    Async(&'a Block, Vec<Binding<'a>>),
}

impl<'a> Evaluator<'a> {
    pub(super) fn is_worth_running(&mut self, function: usize, arguments: &[Argument<'a>]) -> bool {
        arguments.iter().any(|argument| argument.value.is_builder())
            || self.calls.lead_to_app.contains(&function)
            || self.returns_builder(function)
    }

    pub(super) fn returns_builder(&mut self, id: usize) -> bool {
        if let Some(known) = self.calls.builds.get(&id) {
            return *known;
        }
        let function = &self.sources.functions.functions[id];
        let builds = match &function.signature.output {
            ReturnType::Type(_, ty) => self.sources.mentions_actix(function, ty),
            ReturnType::Default => false,
        };
        self.calls.builds.insert(id, builds);
        builds
    }

    pub(super) fn call(&mut self, call: &'a ExprCall, expr: &'a Expr) -> Option<Value<'a>> {
        let Expr::Path(function) = ungrouped_expression(&call.func) else {
            let callee = self.evaluate(&call.func)?;
            let arguments = self.arguments(&call.args)?;
            return self.call_value(callee, arguments, expr);
        };
        let path = &function.path;
        let variable = path
            .get_ident()
            .and_then(|name| self.state.get(&name.to_string()).cloned());
        if let Some(callee) = variable {
            let arguments = self.arguments(&call.args)?;
            return self.call_value(callee, arguments, expr);
        }
        if let Some(constructor) = self.sources.constructor(self.current(), path) {
            return self.construct(constructor, call, expr);
        }
        if let Some(constructor) = self.sources.possible_constructor(self.current(), path) {
            let value = self.construct(constructor, call, expr)?;
            return Some(self.changed(value, Gap::at(Cause::TooLarge, expr)));
        }
        if let Some(exchange) = self.exchange(path, call) {
            return self.run_exchange(exchange);
        }
        let mut arguments = self.arguments(&call.args)?;
        match call_model(path) {
            Some(CallModel::ProcessExit) => return None,
            Some(CallModel::Failure) => {
                self.give_away_all(&arguments, Cause::Value, expr);
                return Some(Value::Failure);
            }
            Some(CallModel::EmptyList) => return Some(Value::List(Ordered::default())),
            Some(CallModel::Wrapper) if arguments.len() == 1 => {
                return arguments.pop().map(|argument| argument.value.in_wrapper());
            }
            Some(CallModel::Pointer) if arguments.len() == 1 => {
                return arguments.pop().map(|argument| argument.value);
            }
            Some(CallModel::Wrapper | CallModel::Pointer) | None => {}
        }
        match self.sources.resolve(self.function, path) {
            Ok(functions) => self.call_functions(&functions, arguments, expr),
            Err(_) if self.sources.is_actix_function(self.current(), path) => {
                for argument in &arguments {
                    match &argument.value {
                        app @ Value::App(_) => self.record_apps(app),
                        value => self.give_away(value, Gap::at(Cause::OutsideWorkspace, expr)),
                    }
                }
                Some(self.unknown(Cause::OutsideWorkspace, expr))
            }
            Err(cause) => {
                let value = self.give_away_all(&arguments, cause, expr);
                let ty = self.sources.type_of_path(self.function, path);
                Some(with_type(value, ty))
            }
        }
    }

    fn exchange(&self, path: &Path, call: &'a ExprCall) -> Option<Exchange<'a>> {
        let name =
            self.sources
                .external(self.current(), path, Namespace::Value, |path| match path {
                    ["core" | "std", "mem", name @ ("replace" | "swap" | "take")] => {
                        Some((*name).to_owned())
                    }
                    _ => None,
                })?;
        let variable = |place: usize| match ungrouped_expression(call.args.get(place)?) {
            Expr::Reference(node) => plain_variable(&node.expr)
                .filter(|name| !matches!(self.state.get(name), None | Some(Value::Config(_)))),
            _ => None,
        };
        Some(match name.as_str() {
            "replace" => Exchange::Replace(variable(0)?, call.args.get(1)?),
            "swap" => Exchange::Swap(variable(0)?, variable(1)?),
            _ => Exchange::Take(variable(0)?),
        })
    }

    fn run_exchange(&mut self, exchange: Exchange<'a>) -> Option<Value<'a>> {
        match exchange {
            Exchange::Replace(name, new) => {
                let new = self.evaluate(new)?;
                let old = self.state.move_out(&name);
                self.state.assign(&name, new);
                old
            }
            Exchange::Swap(left, right) => {
                let old = self.state.move_out(&left)?;
                let new = self.state.move_out(&right)?;
                self.state.assign(&left, new);
                self.state.assign(&right, old);
                Some(Value::unknown(Cause::Value))
            }
            Exchange::Take(name) => {
                let old = self.state.move_out(&name)?;
                if let Value::List(_) = old {
                    self.state.assign(&name, Value::List(Ordered::default()));
                }
                Some(old)
            }
        }
    }

    fn call_functions(
        &mut self,
        functions: &[usize],
        arguments: Vec<Argument<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let returned = match functions {
            [function] => self.sources.returned_type(*function),
            _ => None,
        };
        let is_worth = functions
            .iter()
            .any(|function| self.is_worth_running(*function, &arguments));
        if !is_worth {
            let value = self.give_away_all(&arguments, Cause::CustomService, expr);
            return Some(with_type(value, returned));
        }
        let values: Vec<Value<'a>> = one_for_each_parameter(arguments)
            .into_iter()
            .map(|argument| argument.value)
            .collect();
        let value = match functions {
            [function] => self.run(Callee::Function(*function), values, expr),
            _ => self.each(functions, |evaluator, function| {
                evaluator.run(Callee::Function(*function), values.clone(), expr)
            }),
        };
        value.map(|value| with_type(value, returned))
    }

    pub(super) fn call_value(
        &mut self,
        callee: Value<'a>,
        arguments: Vec<Argument<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        match callee {
            Value::Functions(functions) => self.call_functions(&functions, arguments, expr),
            Value::Closure(closure) => {
                let values = one_for_each_parameter(arguments).into_iter();
                let values = values.map(|argument| argument.value).collect();
                self.run(Callee::Closure(&closure), values, expr)
            }
            Value::OneOf(callees) => self.each(callees, |evaluator, callee| {
                evaluator.call_value(callee, arguments.clone(), expr)
            }),
            Value::Unknown(unknown) => Some(self.give_away_all(&arguments, unknown.cause, expr)),
            callee => {
                self.give_away(&callee, Gap::at(Cause::Value, expr));
                Some(self.give_away_all(&arguments, Cause::Value, expr))
            }
        }
    }

    pub(super) fn call_closure(
        &mut self,
        closure: &Closure<'a>,
        arguments: Vec<Value<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        self.run(Callee::Closure(closure), arguments, expr)
    }

    pub(super) fn run_async(&mut self, block: &'a Block, captured: Vec<Binding<'a>>) -> Value<'a> {
        self.run_body(Callee::Async(block, captured), Vec::new())
    }

    pub(super) fn run(
        &mut self,
        callee: Callee<'_, 'a>,
        arguments: Vec<Value<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let (refused, is_async) = match &callee {
            Callee::Function(id) => {
                let is_active = self.calls.active.contains(id);
                let signature = self.sources.functions.functions[*id].signature;
                (
                    is_active.then_some(Cause::Recursion),
                    signature.asyncness.is_some(),
                )
            }
            Callee::Closure(closure) => (None, closure.syntax.asyncness.is_some()),
            Callee::Async(..) => (None, false),
        };
        let too_large = self.calls.is_exhausted().then_some(Cause::TooLarge);
        let refused = refused
            .or(too_large)
            .or(has_conditional_inputs(&callee).then_some(Cause::Value));
        if let Some(cause) = refused {
            if let Callee::Closure(closure) = &callee {
                self.give_away_captured(closure, Gap::at(cause, expr));
            }
            let arguments = arguments.into_iter().map(|value| Argument {
                syntax: expr,
                value,
                presence: Presence::Always,
            });
            let arguments = arguments.collect::<Vec<_>>();
            return Some(self.give_away_all(&arguments, cause, expr));
        }
        if is_async && !self.is_awaited(expr) {
            return Some(self.maybe(|evaluator| Some(evaluator.run_body(callee, arguments))));
        }
        Some(self.run_body(callee, arguments))
    }

    pub(super) fn run_root(&mut self, id: usize) -> (Value<'a>, Vec<Group<'a>>) {
        self.calls.reset();
        self.function = id;
        let function = &self.sources.functions.functions[id];
        let mut arguments = Vec::new();
        for inputs in parameters(function) {
            let is_config = inputs.iter().any(|input| match input {
                FnArg::Typed(input) => self.sources.is_config(function, &input.ty),
                FnArg::Receiver(_) => false,
            });
            arguments.push(if is_config {
                Value::Config(self.add_config(function.signature.ident.span()))
            } else {
                Value::unknown(Cause::Parameter)
            });
        }
        let value = self.run_body(Callee::Function(id), arguments);
        (value, std::mem::take(&mut self.state.configs))
    }

    fn run_body(&mut self, callee: Callee<'_, 'a>, arguments: Vec<Value<'a>>) -> Value<'a> {
        let (function, captured) = match &callee {
            Callee::Function(id) => (*id, Vec::new()),
            Callee::Closure(closure) => (closure.function, closure.captured.to_vec()),
            Callee::Async(_, captured) => (self.function, captured.clone()),
        };
        let caller_bindings: Vec<Binding<'a>> = self.state.enter(captured);
        let caller = std::mem::replace(&mut self.function, function);
        let caller_exits = std::mem::take(&mut self.exits);
        self.calls.count += 1;
        self.calls.count_in_scan += 1;
        self.calls.depth += 1;

        let end = match callee {
            Callee::Function(id) => {
                self.calls.active.push(id);
                self.outcome.visited.insert(id);
                let function = &self.sources.functions.functions[id];
                let mut arguments = arguments.into_iter();
                for inputs in parameters(function) {
                    let value = arguments.next();
                    for input in inputs {
                        self.bind_input(input, value.clone());
                    }
                }
                let end = self.block(function.block);
                self.calls.active.pop();
                end
            }
            Callee::Closure(closure) => {
                let mut arguments = arguments.into_iter();
                for pat in &closure.syntax.inputs {
                    self.bind_parameter(pat, None, arguments.next());
                }
                self.evaluate(&closure.syntax.body)
            }
            Callee::Async(block, _) => self.block(block),
        };

        self.calls.depth -= 1;
        self.function = caller;
        if end.is_some() {
            self.leave_block(0);
        }
        let configs = std::mem::take(&mut self.state.configs);
        self.state.enter(caller_bindings);
        let mut ends = std::mem::replace(&mut self.exits, caller_exits).returns;
        match end {
            Some(value) => ends.push((value, configs)),
            None if ends.is_empty() => ends.push((Value::unknown(Cause::Value), configs)),
            None => {}
        }
        let joined = ends
            .into_iter()
            .reduce(|(left, left_configs), (right, right_configs)| {
                (left.join(right), join_configs(left_configs, right_configs))
            });
        match joined {
            Some((value, configs)) => {
                self.state.configs = configs;
                value
            }
            None => Value::unknown(Cause::Value),
        }
    }

    fn bind_input(&mut self, input: &FnArg, value: Option<Value<'a>>) {
        match input {
            FnArg::Typed(input) => self.bind_parameter(&input.pat, Some(&input.ty), value),
            FnArg::Receiver(input) => {
                let value = value.unwrap_or_else(|| Value::unknown(Cause::Value));
                let value = with_type(value, self.sources.owner(self.function));
                self.state
                    .bind("self".to_owned(), value, input.mutability.is_some());
            }
        }
    }

    fn bind_parameter(&mut self, pat: &Pat, ty: Option<&Type>, value: Option<Value<'a>>) {
        let value = value.unwrap_or_else(|| Value::unknown(Cause::Value));
        let part = match &value {
            Value::Unknown(unknown) => Value::unknown(unknown.cause),
            _ => Value::unknown(Cause::Value),
        };
        let ty = ty.or_else(|| type_in_pattern(pat));
        let ty = ty.and_then(|ty| self.sources.type_of(self.function, ty));
        self.bind(pat, with_type(value, ty), &part);
    }

    pub(super) fn add_unresolved_service(&mut self, config: usize, unresolved: Unresolved) {
        let number = self.next_number();
        if let Some(config) = self.state.configs.get_mut(config) {
            let service = Service::Unresolved(unresolved);
            config.services.push(number, Presence::Always, service);
        }
    }
}

enum Exchange<'a> {
    Replace(String, &'a Expr),
    Swap(String, String),
    Take(String),
}

pub(super) fn with_type(value: Value<'_>, ty: Option<Rc<TypeKey>>) -> Value<'_> {
    match value {
        Value::Unknown(unknown) => Value::Unknown(Unknown {
            ty: unknown.ty.or(ty),
            ..unknown
        }),
        value => value,
    }
}

pub(super) fn one_for_each_parameter(arguments: Vec<Argument<'_>>) -> Vec<Argument<'_>> {
    let mut joined: Vec<Argument<'_>> = Vec::new();
    for argument in arguments {
        match joined.last_mut() {
            Some(last)
                if last.presence == Presence::Conditional
                    && argument.presence == Presence::Conditional =>
            {
                let first = std::mem::replace(&mut last.value, Value::Failure);
                last.value = Value::one_of([first, argument.value]);
            }
            _ => joined.push(argument),
        }
    }
    joined
}

fn parameters<'f>(function: &Function<'f>) -> Vec<Vec<&'f FnArg>> {
    let mut groups: Vec<Vec<&FnArg>> = Vec::new();
    let mut is_last_conditional = false;
    for input in &function.signature.inputs {
        let attributes = match input {
            FnArg::Typed(input) => &input.attrs,
            FnArg::Receiver(input) => &input.attrs,
        };
        if is_test_only(attributes) {
            continue;
        }
        let is_conditional = is_conditional(attributes);
        match groups.last_mut() {
            Some(last) if is_last_conditional && is_conditional => last.push(input),
            _ => groups.push(vec![input]),
        }
        is_last_conditional = is_conditional;
    }
    groups
}

fn has_conditional_inputs(callee: &Callee<'_, '_>) -> bool {
    match callee {
        Callee::Closure(closure) => closure.syntax.inputs.iter().any(|input| match input {
            Pat::Type(pat) => is_conditional(&pat.attrs),
            Pat::Ident(pat) => is_conditional(&pat.attrs),
            _ => false,
        }),
        Callee::Function(_) | Callee::Async(..) => false,
    }
}

fn type_in_pattern(pat: &Pat) -> Option<&Type> {
    match pat {
        Pat::Type(pat) => Some(&pat.ty),
        _ => None,
    }
}
