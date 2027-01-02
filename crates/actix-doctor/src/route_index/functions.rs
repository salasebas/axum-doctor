//! Runs the functions, methods and closures that build or receive a builder.

use std::collections::{BTreeMap, BTreeSet};

use syn::{Expr, ExprCall, ExprMethodCall, FnArg, Pat, Path, ReturnType};
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{Cause, Service, Unresolved};

use super::bindings::{join_configs, Binding};
use super::calls::effect;
use super::evaluate::{Argument, Evaluator};
use super::values::{Closure, Group, Unknown, Value};

const MAX_DEPTH: usize = 48;
const MAX_CALLS: usize = 20_000;

/// Which functions run now, and which ones are worth running.
#[derive(Default)]
pub(super) struct Calls {
    active: Vec<usize>,
    depth: usize,
    count: usize,
    /// Whether the signature of a function mentions a builder.
    builds: BTreeMap<usize, bool>,
    /// Functions that lead to an `App::new()` without showing it in their signature.
    pub(super) lead_to_app: BTreeSet<usize>,
}

impl Calls {
    pub(super) fn reset(&mut self) {
        self.count = 0;
    }
}

enum Callee<'c, 'a> {
    Function(usize),
    Closure(&'c Closure<'a>),
}

impl<'a> Evaluator<'a> {
    /// The functions that a path names in the current one.
    ///
    /// # Errors
    ///
    /// Returns why the path does not name a function of the workspace.
    pub(super) fn resolve(&self, path: &Path) -> Result<Vec<usize>, Cause> {
        let index = self.sources.functions;
        let caller = self.current();
        if let Some(nested) = index.nested(caller, path) {
            return Ok(vec![nested]);
        }
        let mut found = index.candidates(caller, path);
        if found.len() > 1 {
            let place = |id: usize| {
                let function = &index.functions[id];
                (&function.file.target, &function.module)
            };
            let is_near = |id: &usize| place(*id) == (&caller.file.target, &caller.module);
            if found.iter().any(is_near) {
                found.retain(is_near);
            } else {
                let of_type = self.sources.methods_of_type(caller, path, &found);
                if !of_type.is_empty() {
                    found = of_type;
                }
            }
            if found.iter().any(|id| place(*id) != place(found[0])) {
                return Err(Cause::SeveralFunctions);
            }
        }
        if found.is_empty() {
            let mut declared = self.sources.declared_functions(caller, path).into_iter();
            found = declared.next().unwrap_or_default();
            let is_shadowing = found.iter().any(|id| {
                let function = &index.functions[*id];
                function.module == caller.module && function.file.target == caller.file.target
            });
            if !is_shadowing && declared.next().is_some() {
                return Err(Cause::SeveralFunctions);
            }
        }
        if found.is_empty() {
            found.extend(self.sources.inherited_method(caller, path));
        }
        if found.is_empty() {
            return Err(self.sources.paths.cause(caller, path));
        }
        Ok(found)
    }

    fn is_worth_running(&mut self, function: usize, arguments: &[Argument<'a>]) -> bool {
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
            ReturnType::Type(_, ty) => self.sources.paths.mentions_actix(function, ty),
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
        if let Some(constructor) = self.sources.paths.constructor(self.current(), path) {
            return self.construct(constructor, call, expr);
        }
        if is_process_exit(path) {
            return None;
        }
        let mut arguments = self.arguments(&call.args)?;
        if is_wrapper(path) && arguments.len() == 1 {
            return arguments.pop().map(|argument| argument.value);
        }
        match self.resolve(path) {
            Ok(functions) => self.call_functions(&functions, arguments, expr),
            Err(_) if self.sources.paths.is_actix_function(self.current(), path) => {
                for argument in &arguments {
                    self.escape(&argument.value, Cause::OutsideWorkspace, expr);
                }
                Some(self.unknown(Cause::OutsideWorkspace, expr))
            }
            Err(cause) => Some(self.escape_all(&arguments, cause, expr)),
        }
    }

    fn call_functions(
        &mut self,
        functions: &[usize],
        arguments: Vec<Argument<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let is_worth = functions
            .iter()
            .any(|function| self.is_worth_running(*function, &arguments));
        if !is_worth {
            return Some(self.escape_all(&arguments, Cause::CustomService, expr));
        }
        let values: Vec<Value<'a>> = arguments
            .into_iter()
            .map(|argument| argument.value)
            .collect();
        match functions {
            [function] => self.run(&Callee::Function(*function), values, expr),
            _ => self.each(functions, |evaluator, function| {
                evaluator.run(&Callee::Function(*function), values.clone(), expr)
            }),
        }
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
                let values = arguments.into_iter().map(|argument| argument.value);
                self.run(&Callee::Closure(&closure), values.collect(), expr)
            }
            Value::OneOf(callees) => {
                let values: Vec<_> = arguments
                    .into_iter()
                    .map(|argument| (argument.syntax, argument.value))
                    .collect();
                self.each(callees, |evaluator, callee| {
                    let arguments = values
                        .iter()
                        .map(|(syntax, value)| Argument {
                            syntax,
                            value: value.clone(),
                        })
                        .collect();
                    evaluator.call_value(callee, arguments, expr)
                })
            }
            Value::Unknown(unknown) => Some(self.escape_all(&arguments, unknown.cause, expr)),
            _ => Some(self.escape_all(&arguments, Cause::Value, expr)),
        }
    }

    pub(super) fn call_closure(
        &mut self,
        closure: &Closure<'a>,
        arguments: Vec<Value<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        self.run(&Callee::Closure(closure), arguments, expr)
    }

    fn run(
        &mut self,
        callee: &Callee<'_, 'a>,
        arguments: Vec<Value<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let refused = match callee {
            Callee::Function(id) if self.calls.active.contains(id) => Some(Cause::Recursion),
            _ if self.calls.depth >= MAX_DEPTH || self.calls.count >= MAX_CALLS => {
                Some(Cause::TooLarge)
            }
            _ => None,
        };
        if let Some(cause) = refused {
            let arguments = arguments.into_iter().map(|value| Argument {
                syntax: expr,
                value,
            });
            let arguments = arguments.collect::<Vec<_>>();
            return Some(self.escape_all(&arguments, cause, expr));
        }
        Some(self.run_body(callee, arguments))
    }

    /// Runs a function on its own. Its parameters are unknown, except `&mut ServiceConfig`.
    pub(super) fn run_root(&mut self, id: usize) -> (Value<'a>, Vec<Group<'a>>) {
        self.calls.reset();
        self.function = id;
        let function = &self.sources.functions.functions[id];
        let mut arguments = Vec::new();
        for input in &function.signature.inputs {
            let is_config = match input {
                FnArg::Typed(input) => self.sources.paths.is_config(function, &input.ty),
                FnArg::Receiver(_) => false,
            };
            arguments.push(if is_config {
                Value::Config(self.add_config(function.signature.ident.span()))
            } else {
                Value::unknown(Cause::Parameter)
            });
        }
        let value = self.run_body(&Callee::Function(id), arguments);
        (value, std::mem::take(&mut self.state.configs))
    }

    fn run_body(&mut self, callee: &Callee<'_, 'a>, arguments: Vec<Value<'a>>) -> Value<'a> {
        let (function, captured) = match callee {
            Callee::Function(id) => (*id, Vec::new()),
            Callee::Closure(closure) => (closure.function, closure.captured.to_vec()),
        };
        let caller_bindings: Vec<Binding<'a>> = self.state.enter(captured);
        let caller = std::mem::replace(&mut self.function, function);
        let caller_returns = std::mem::take(&mut self.returns);
        let caller_exits = std::mem::take(&mut self.loop_exits);
        self.calls.count += 1;
        self.calls.depth += 1;

        let end = match callee {
            Callee::Function(id) => {
                self.calls.active.push(*id);
                self.outcome.visited.insert(*id);
                let function = &self.sources.functions.functions[*id];
                let parameters = function.signature.inputs.iter();
                self.bind_parameters(parameters.map(parameter), arguments);
                let end = self.block(function.block);
                self.calls.active.pop();
                end
            }
            Callee::Closure(closure) => {
                let parameters = closure.syntax.inputs.iter();
                self.bind_parameters(parameters.map(Some), arguments);
                self.evaluate(&closure.syntax.body)
            }
        };

        self.calls.depth -= 1;
        self.loop_exits = caller_exits;
        self.function = caller;
        let configs = std::mem::take(&mut self.state.configs);
        self.state.enter(caller_bindings);
        let mut ends = std::mem::replace(&mut self.returns, caller_returns);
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

    fn bind_parameters<'p>(
        &mut self,
        parameters: impl Iterator<Item = Option<&'p Pat>>,
        arguments: Vec<Value<'a>>,
    ) {
        let mut arguments = arguments.into_iter();
        for parameter in parameters {
            let value = arguments
                .next()
                .unwrap_or_else(|| Value::unknown(Cause::Value));
            match parameter {
                Some(pat) => {
                    let part = match &value {
                        Value::Unknown(unknown) => Value::unknown(unknown.cause),
                        _ => Value::unknown(Cause::Value),
                    };
                    self.state.bind_pattern(pat, value, &part);
                }
                None => self.state.bind("self".to_owned(), value),
            }
        }
    }

    pub(super) fn method_calls(&mut self, expr: &'a Expr) -> Option<Value<'a>> {
        let mut calls: Vec<(&'a Expr, &'a ExprMethodCall)> = Vec::new();
        let mut receiver = expr;
        while let Expr::MethodCall(call) = ungrouped_expression(receiver) {
            calls.push((receiver, call));
            receiver = &call.receiver;
        }
        let mut value = self.evaluate(receiver)?;
        for (expr, call) in calls.into_iter().rev() {
            value = self.method_call(value, call, expr)?;
        }
        Some(value)
    }

    fn method_call(
        &mut self,
        value: Value<'a>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let name = call.method.to_string();
        if let Some(receiver) = value.receiver() {
            return match effect(receiver, &name) {
                Some(effect) => self.apply(value, effect, call),
                None => self.workspace_method(value, call, expr),
            };
        }
        match value {
            Value::OneOf(values) if values.iter().any(Value::is_builder) => {
                let mut results = Vec::new();
                for value in values {
                    results.push(self.method_call(value, call, expr)?);
                }
                Some(Value::OneOf(results))
            }
            Value::Text(_)
                if matches!(
                    name.as_str(),
                    "as_ref" | "as_str" | "clone" | "into" | "to_owned" | "to_string"
                ) =>
            {
                Some(value)
            }
            Value::Functions(_) | Value::Closure(_) | Value::List(_) | Value::OneOf(_)
                if matches!(name.as_str(), "clone" | "into" | "unwrap" | "expect") =>
            {
                Some(value)
            }
            value => self.workspace_method(value, call, expr),
        }
    }

    /// Runs a method of the workspace, or marks what it may have changed.
    fn workspace_method(
        &mut self,
        receiver: Value<'a>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let mut arguments = self.arguments(&call.args)?;
        let name = call.method.to_string();
        let index = self.sources.functions;
        let caller = self.current();
        let is_self =
            matches!(call.receiver.as_ref(), Expr::Path(path) if path.path.is_ident("self"));
        let own = caller
            .owner
            .as_ref()
            .filter(|_| is_self)
            .and_then(|owner| index.method(caller, owner, &name));
        let methods = match own {
            Some(method) => vec![method],
            None if is_associated(&call.receiver) => self.associated(call),
            None => {
                let mut methods = index.methods_named(&name, &caller.file.package);
                methods.retain(|id| {
                    index.functions[*id].signature.inputs.len() == arguments.len() + 1
                });
                methods
            }
        };
        let is_changed = receiver.is_builder();
        let is_worth = is_changed
            || methods
                .iter()
                .any(|method| self.is_worth_running(*method, &arguments));
        if let ([method], true) = (methods.as_slice(), is_worth) {
            arguments.insert(
                0,
                Argument {
                    syntax: &call.receiver,
                    value: receiver,
                },
            );
            let values = arguments.into_iter().map(|argument| argument.value);
            return self.run(&Callee::Function(*method), values.collect(), expr);
        }
        if is_changed {
            self.escape_all(&arguments, Cause::UnknownMethod, expr);
            return Some(self.with_unknown_call(receiver, call));
        }
        let passes_builder = arguments.iter().any(|argument| argument.value.is_builder());
        let cause = match &receiver {
            Value::Unknown(Unknown {
                cause: cause @ (Cause::OutsideWorkspace | Cause::Parameter),
                ..
            }) if !passes_builder => *cause,
            _ => Cause::UnknownMethod,
        };
        Some(self.escape_all(&arguments, cause, expr))
    }

    /// The method of `Type::Variant.method()`.
    fn associated(&self, call: &ExprMethodCall) -> Vec<usize> {
        let Expr::Path(receiver) = call.receiver.as_ref() else {
            return Vec::new();
        };
        let mut path = receiver.path.clone();
        if let Some(last) = path.segments.last_mut() {
            *last = call.method.clone().into();
        }
        self.resolve(&path).unwrap_or_default()
    }

    /// Gives up on a call, and keeps what it may have done with its arguments.
    pub(super) fn escape_all(
        &mut self,
        arguments: &[Argument<'a>],
        cause: Cause,
        expr: &'a Expr,
    ) -> Value<'a> {
        let mut passed = None;
        for argument in arguments {
            self.escape(&argument.value, cause, expr);
            if let Value::App(app) = &argument.value {
                passed = Some(app.clone());
            }
        }
        match passed {
            Some(mut app) => {
                let unresolved = self.unresolved(cause, None, expr);
                let number = self.next_number();
                app.services.push(number, Service::Unresolved(unresolved));
                Value::App(app)
            }
            None => self.unknown(cause, expr),
        }
    }

    pub(super) fn escape(&mut self, value: &Value<'a>, cause: Cause, expr: &'a Expr) {
        match value {
            Value::Config(config) => {
                let unresolved = self.unresolved(cause, None, expr);
                self.add_unresolved_service(*config, unresolved);
            }
            Value::Closure(closure) => {
                let result = self.maybe(|evaluator| evaluator.call_closure(closure, vec![], expr));
                self.record_apps(&result);
            }
            Value::List(values) | Value::OneOf(values) => {
                for value in values {
                    self.escape(value, cause, expr);
                }
            }
            value => self.record_apps(value),
        }
    }

    pub(super) fn add_unresolved_service(&mut self, config: usize, unresolved: Unresolved) {
        let number = self.next_number();
        if let Some(config) = self.state.configs.get_mut(config) {
            config
                .services
                .push(number, Service::Unresolved(unresolved));
        }
    }
}

fn parameter(input: &FnArg) -> Option<&Pat> {
    match input {
        FnArg::Typed(input) => Some(&input.pat),
        FnArg::Receiver(_) => None,
    }
}

fn is_associated(receiver: &Expr) -> bool {
    matches!(receiver, Expr::Path(path) if path.qself.is_none() && path.path.segments.len() > 1)
}

/// `Some(value)` and the like, which do not change what the value registers.
fn is_wrapper(path: &Path) -> bool {
    if matches!(last_segment(path).as_str(), "Ok" | "Some") {
        return true;
    }
    let segments = &path.segments;
    segments.len() >= 2
        && segments[segments.len() - 1].ident == "new"
        && ["Arc", "Box", "Rc"]
            .iter()
            .any(|name| segments[segments.len() - 2].ident == name)
}

fn is_process_exit(path: &Path) -> bool {
    let segments = &path.segments;
    segments.len() >= 2
        && segments[segments.len() - 1].ident == "exit"
        && segments[segments.len() - 2].ident == "process"
}
