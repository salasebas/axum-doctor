use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use syn::{Block, Expr, ExprCall, ExprMethodCall, FnArg, Pat, Path, ReturnType, Type};
use web_doctor_core::rust_rules::{is_conditional, is_test_only};
use web_doctor_engine::functions::Function;
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{Cause, Presence, Service, Unresolved};

use super::bindings::{join_configs, Binding};
use super::calls::effect;
use super::changes::{only_reads, variable_of};
use super::evaluate::{Argument, Evaluator};
use super::names::Namespace;
use super::ordered::Ordered;
use super::types::TypeKey;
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

    fn is_exhausted(&self) -> bool {
        self.depth >= MAX_DEPTH
            || self.count >= MAX_CALLS
            || self.count_in_scan >= MAX_CALLS_IN_SCAN
    }
}

enum Callee<'c, 'a> {
    Function(usize),
    Closure(&'c Closure<'a>),
    Async(&'a Block),
}

impl<'a> Evaluator<'a> {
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
        if let Some(value) = self.exchange(path, call) {
            return Some(value);
        }
        let mut arguments = self.arguments(&call.args)?;
        if is_process_exit(path) {
            return None;
        }
        if path.is_ident("Err") {
            self.escape_all(&arguments, Cause::Value, expr);
            return Some(Value::Failure);
        }
        if is_empty_list(path) {
            return Some(Value::List(Ordered::default()));
        }
        if is_wrapper(path) && arguments.len() == 1 {
            return arguments.pop().map(|argument| argument.value);
        }
        match self.sources.resolve(self.function, path) {
            Ok(functions) => self.call_functions(&functions, arguments, expr),
            Err(_) if self.sources.is_actix_function(self.current(), path) => {
                for argument in &arguments {
                    self.escape(&argument.value, Cause::OutsideWorkspace, expr);
                }
                Some(self.unknown(Cause::OutsideWorkspace, expr))
            }
            Err(cause) => {
                let value = self.escape_all(&arguments, cause, expr);
                let ty = self.sources.type_of_path(self.function, path);
                Some(with_type(value, ty))
            }
        }
    }

    fn exchange(&mut self, path: &Path, call: &'a ExprCall) -> Option<Value<'a>> {
        let exchange = self
            .sources
            .external(self.current(), path, Namespace::Value, |path| match path {
                ["core" | "std", "mem", "replace"] => Some(Exchange::Replace),
                ["core" | "std", "mem", "swap"] => Some(Exchange::Swap),
                ["core" | "std", "mem", "take"] => Some(Exchange::Take),
                _ => None,
            })?;
        let variable = |argument: Option<&Expr>| match argument {
            Some(Expr::Reference(node)) => match ungrouped_expression(&node.expr) {
                Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
                _ => None,
            },
            _ => None,
        };
        let name = variable(call.args.first())?;
        let old = self.state.get(&name)?.clone();
        let new = match exchange {
            Exchange::Replace => self.evaluate(call.args.get(1)?)?,
            Exchange::Swap => {
                let other = variable(call.args.get(1))?;
                let new = self.state.get(&other)?.clone();
                self.state.assign(&other, old.clone());
                new
            }
            Exchange::Take if matches!(old, Value::List(_)) => Value::List(Ordered::default()),
            Exchange::Take => Value::unknown(Cause::Value),
        };
        self.state.assign(&name, new);
        Some(match exchange {
            Exchange::Swap => Value::unknown(Cause::Value),
            Exchange::Replace | Exchange::Take => old,
        })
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
            let value = self.escape_all(&arguments, Cause::CustomService, expr);
            return Some(with_type(value, returned));
        }
        let values: Vec<Value<'a>> = one_for_each_parameter(arguments)
            .into_iter()
            .map(|argument| argument.value)
            .collect();
        let value = match functions {
            [function] => self.run(&Callee::Function(*function), values, expr),
            _ => self.each(functions, |evaluator, function| {
                evaluator.run(&Callee::Function(*function), values.clone(), expr)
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
                self.run(&Callee::Closure(&closure), values, expr)
            }
            Value::OneOf(callees) => self.each(callees, |evaluator, callee| {
                evaluator.call_value(callee, arguments.clone(), expr)
            }),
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

    pub(super) fn run_async(&mut self, block: &'a Block) -> Option<Value<'a>> {
        Some(self.run_body(&Callee::Async(block), Vec::new()))
    }

    fn run(
        &mut self,
        callee: &Callee<'_, 'a>,
        arguments: Vec<Value<'a>>,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let refused = match callee {
            Callee::Function(id) if self.calls.active.contains(id) => Some(Cause::Recursion),
            _ if self.calls.is_exhausted() => Some(Cause::TooLarge),
            _ => None,
        };
        if let Some(cause) = refused {
            let arguments = arguments.into_iter().map(|value| Argument {
                syntax: expr,
                value,
                presence: Presence::Always,
            });
            let arguments = arguments.collect::<Vec<_>>();
            return Some(self.escape_all(&arguments, cause, expr));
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
        let value = self.run_body(&Callee::Function(id), arguments);
        (value, std::mem::take(&mut self.state.configs))
    }

    fn run_body(&mut self, callee: &Callee<'_, 'a>, arguments: Vec<Value<'a>>) -> Value<'a> {
        let (function, captured) = match callee {
            Callee::Function(id) => (*id, Vec::new()),
            Callee::Closure(closure) => (closure.function, closure.captured.to_vec()),
            Callee::Async(_) => (self.function, self.state.bindings().to_vec()),
        };
        let caller_bindings: Vec<Binding<'a>> = self.state.enter(captured);
        let caller = std::mem::replace(&mut self.function, function);
        let caller_exits = std::mem::take(&mut self.exits);
        self.calls.count += 1;
        self.calls.count_in_scan += 1;
        self.calls.depth += 1;

        let end = match callee {
            Callee::Function(id) => {
                self.calls.active.push(*id);
                self.outcome.visited.insert(*id);
                let function = &self.sources.functions.functions[*id];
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
            Callee::Async(block) => self.block(block),
        };

        self.calls.depth -= 1;
        self.function = caller;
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
            FnArg::Receiver(_) => {
                let value = value.unwrap_or_else(|| Value::unknown(Cause::Value));
                let value = with_type(value, self.sources.owner(self.function));
                self.state.bind("self".to_owned(), value);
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
        self.state.bind_pattern(pat, with_type(value, ty), &part);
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
        let is_known = !matches!(value, Value::Unknown(_));
        match name.as_str() {
            "expect" | "unwrap" if is_known => {
                self.arguments(&call.args)?;
                return (!matches!(value, Value::Failure)).then(|| value.into_success());
            }
            "as_mut" | "as_ref" | "clone" | "context" | "inspect_err" | "into" | "map_err"
            | "ok" | "ok_or" | "ok_or_else" | "to_owned" | "with_context"
                if is_known =>
            {
                self.arguments(&call.args)?;
                return Some(value);
            }
            "or" | "or_else" | "unwrap_or" | "unwrap_or_default" | "unwrap_or_else"
                if !matches!(value, Value::Guard(_))
                    && (value.is_builder() || matches!(value, Value::Failure)) =>
            {
                return self.alternative(value, call, expr);
            }
            "take" if value.is_builder() && call.args.is_empty() => {
                if let Some(variable) = variable_of(&call.receiver) {
                    self.state.assign(&variable, Value::Failure);
                    return Some(value);
                }
            }
            _ => {}
        }
        if let Some(receiver) = value.receiver() {
            return match effect(receiver, &name) {
                Some(effect) => self.apply(value, effect, call),
                None => self.workspace_method(value, call, expr),
            };
        }
        match value {
            Value::OneOf(values) if values.iter().any(Value::is_builder) => self
                .each(values, |evaluator, value| {
                    evaluator.method_call(value, call, expr)
                }),
            Value::Failure => {
                self.arguments(&call.args)?;
                Some(Value::Failure)
            }
            Value::List(list) => self.list_method(list, call, expr),
            value => {
                if matches!(name.as_str(), "as_str" | "to_string") && value.is_text() {
                    return Some(value);
                }
                if value.is_text() && !only_reads(&name) {
                    self.forget_variable_of(&call.receiver, Cause::Value, expr);
                }
                self.workspace_method(value, call, expr)
            }
        }
    }

    fn alternative(
        &mut self,
        value: Value<'a>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let argument = self.arguments(&call.args)?.pop();
        let is_lazy = call.method.to_string().ends_with("else");
        let other = match argument {
            Some(argument) if is_lazy => self.maybe(|evaluator| {
                evaluator.call_value(argument.value, Vec::new(), argument.syntax)
            }),
            Some(argument) => argument.value,
            None => self.unknown(Cause::Value, expr),
        };
        Some(Value::one_of([value.into_success(), other]))
    }

    fn list_method(
        &mut self,
        list: Ordered<Value<'a>>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let mut arguments = self.arguments(&call.args)?;
        let variable = match ungrouped_expression(&call.receiver) {
            Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
            _ => None,
        };
        let name = call.method.to_string();
        if let ("push", Some(variable), 1) = (name.as_str(), &variable, arguments.len()) {
            if let Some(argument) = arguments.pop() {
                let number = self.next_number();
                let member = self.list_member(&argument);
                if let Some(Value::List(list)) = self.state.get_mut(variable) {
                    list.push(number, argument.presence, member);
                }
            }
            return Some(Value::unknown(Cause::Value));
        }
        self.record_apps(&Value::List(list.clone()));
        if matches!(name.as_str(), "as_slice" | "to_vec") {
            return Some(Value::List(list));
        }
        if !only_reads(&name) {
            self.forget_variable_of(&call.receiver, Cause::Value, expr);
        }
        self.escape_all(&arguments, Cause::Value, expr);
        Some(self.unknown(Cause::Value, expr))
    }

    fn workspace_method(
        &mut self,
        receiver: Value<'a>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let mut arguments = self.arguments(&call.args)?;
        let name = call.method.to_string();
        let ty = match &receiver {
            Value::Unknown(unknown) => unknown.ty.clone(),
            _ => None,
        };
        let index = self.sources.functions;
        let mut methods = match (receiver.receiver(), &ty) {
            (Some(receiver), _) => receiver
                .type_name()
                .map_or_else(Vec::new, |ty| self.sources.extension_methods(ty, &name)),
            (None, Some(ty)) => self.sources.methods(ty, &name),
            (None, None) => Vec::new(),
        };
        methods.retain(|id| index.functions[*id].signature.inputs.len() == arguments.len() + 1);
        let is_changed = receiver.is_builder();
        let is_worth = is_changed
            || methods
                .iter()
                .any(|method| self.is_worth_running(*method, &arguments));
        let returned = match methods.as_slice() {
            [method] => self.sources.returned_type(*method),
            [] if only_reads(&name) => ty,
            _ => None,
        };
        if let ([method], true) = (methods.as_slice(), is_worth) {
            arguments.insert(
                0,
                Argument {
                    syntax: &call.receiver,
                    value: receiver,
                    presence: Presence::Always,
                },
            );
            let values = arguments.into_iter().map(|argument| argument.value);
            let value = self.run(&Callee::Function(*method), values.collect(), expr)?;
            return Some(with_type(value, returned));
        }
        if is_changed {
            self.escape_all(&arguments, Cause::UnknownMethod, expr);
            let changed = self.with_unknown_call(receiver, call);
            if let Some(variable) = variable_of(&call.receiver) {
                self.state.assign(&variable, changed.clone());
            }
            return Some(changed);
        }
        let passes_builder = arguments.iter().any(|argument| argument.value.is_builder());
        let cause = match &receiver {
            Value::Unknown(Unknown {
                cause: cause @ (Cause::OutsideWorkspace | Cause::Parameter),
                ..
            }) if !passes_builder => *cause,
            _ => Cause::UnknownMethod,
        };
        let value = self.escape_all(&arguments, cause, expr);
        Some(with_type(value, returned))
    }

    pub(super) fn escape_all(
        &mut self,
        arguments: &[Argument<'a>],
        cause: Cause,
        expr: &'a Expr,
    ) -> Value<'a> {
        let mut passed = None;
        for argument in arguments {
            self.escape(&argument.value, cause, expr);
            let is_shared = matches!(
                argument.syntax,
                Expr::Reference(reference) if reference.mutability.is_none()
            );
            if let (Value::App(app), false) = (&argument.value, is_shared) {
                passed = Some(app.clone());
            }
        }
        match passed {
            Some(mut app) => {
                let unresolved = self.unresolved(cause, None, expr);
                let number = self.next_number();
                let service = Service::Unresolved(unresolved);
                app.services.push(number, Presence::Always, service);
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
            Value::List(values) => {
                for (_, value) in values.iter() {
                    self.escape(value, cause, expr);
                }
            }
            Value::OneOf(values) => {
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
            let service = Service::Unresolved(unresolved);
            config.services.push(number, Presence::Always, service);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Exchange {
    Replace,
    Swap,
    Take,
}

fn with_type(value: Value<'_>, ty: Option<Rc<TypeKey>>) -> Value<'_> {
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

fn type_in_pattern(pat: &Pat) -> Option<&Type> {
    match pat {
        Pat::Type(pat) => Some(&pat.ty),
        _ => None,
    }
}

fn is_empty_list(path: &Path) -> bool {
    let mut names = path.segments.iter().rev();
    names
        .next()
        .is_some_and(|name| name.ident == "new" || name.ident == "with_capacity")
        && names.next().is_some_and(|owner| owner.ident == "Vec")
}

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
        && ["abort", "exit"]
            .iter()
            .any(|name| segments[segments.len() - 1].ident == name)
        && segments[segments.len() - 2].ident == "process"
}
