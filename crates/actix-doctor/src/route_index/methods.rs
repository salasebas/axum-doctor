use syn::{Expr, ExprMethodCall, FnArg};
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{Cause, Presence};

use super::calls::{effect, Receiver};
use super::changes::plain_variable;
use super::evaluate::{Argument, Evaluator};
use super::functions::{with_type, Callee};
use super::models::{borrows, keeps_type, only_reads, wrapper_method, WrapperMethod};
use super::ordered::Ordered;
use super::unmodelled::{Gap, Syntax};
use super::values::{Unknown, Value};

impl<'a> Evaluator<'a> {
    pub(super) fn method_calls(&mut self, expr: &'a Expr) -> Option<Value<'a>> {
        let mut calls: Vec<(&'a Expr, &'a ExprMethodCall)> = Vec::new();
        let mut receiver = ungrouped_expression(expr);
        while let Expr::MethodCall(call) = receiver {
            calls.push((receiver, call));
            receiver = ungrouped_expression(&call.receiver);
        }
        let mut value = self.borrowed(receiver)?;
        if let (Some(name), Some((_, call)), true) =
            (plain_variable(receiver), calls.last(), value.holds_app())
        {
            let method = call.method.to_string();
            if !borrows(&method) && method != "take" {
                self.state.move_out(&name);
            }
        }
        for (expr, call) in calls.into_iter().rev() {
            let arguments = self.arguments(&call.args)?;
            value = self.method(value, arguments, call, expr)?;
        }
        Some(value)
    }

    fn method(
        &mut self,
        value: Value<'a>,
        arguments: Vec<Argument<'a>>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let name = call.method.to_string();
        let model = wrapper_method(&name, arguments.len())
            .filter(|model| has_wrapper_method(&value, *model));
        match model {
            Some(WrapperMethod::Unwrap) => return Some(self.success(value, expr)),
            Some(WrapperMethod::Same) => {
                self.give_away_all(&arguments, Cause::Value, expr);
                return Some(value);
            }
            Some(WrapperMethod::Alternative { is_lazy }) => {
                return Some(self.alternative(value, arguments, is_lazy, expr));
            }
            Some(WrapperMethod::Take) => {
                if let Some(variable) = plain_variable(&call.receiver) {
                    self.state.assign(&variable, Value::Failure);
                    return Some(value);
                }
            }
            Some(WrapperMethod::Map) | None => {}
        }
        if let Value::OneOf(values) = value {
            if values
                .iter()
                .any(|value| value.is_builder() || value.runs_code())
            {
                return self.each(values, |evaluator, value| {
                    evaluator.method(value, arguments.clone(), call, expr)
                });
            }
            return self.workspace_method(Value::OneOf(values), arguments, call, expr);
        }
        if let (Some(WrapperMethod::Map), [closure]) = (model, arguments.as_slice()) {
            return self.map(value, closure.clone(), call, expr);
        }
        if let Some(receiver) = value.receiver() {
            return match effect(receiver, &name) {
                Some(effect) => self.apply(value, effect, arguments, call),
                None => self.workspace_method(value, arguments, call, expr),
            };
        }
        match value {
            Value::List(list) => Some(self.list_method(list, arguments, call, expr)),
            value if name == "as_str" && value.is_text() => Some(value),
            value if name == "to_string" && value.is_text() => Some(value),
            value => self.workspace_method(value, arguments, call, expr),
        }
    }

    fn map(
        &mut self,
        value: Value<'a>,
        closure: Argument<'a>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        if matches!(value, Value::Failure) {
            self.give_away_all(&[closure], Cause::Value, expr);
            return Some(value);
        }
        let builder = Argument {
            syntax: &call.receiver,
            value,
            presence: Presence::Always,
        };
        let value = self.call_value(closure.value, vec![builder], closure.syntax)?;
        Some(if call.method == "map" {
            value.in_wrapper()
        } else {
            value
        })
    }

    fn alternative(
        &mut self,
        value: Value<'a>,
        mut arguments: Vec<Argument<'a>>,
        is_lazy: bool,
        expr: &'a Expr,
    ) -> Value<'a> {
        let other = match arguments.pop() {
            Some(argument) if is_lazy => self.maybe(|evaluator| {
                evaluator.call_value(argument.value, Vec::new(), argument.syntax)
            }),
            Some(argument) => argument.value,
            None => self.unknown(Cause::Value, expr),
        };
        match value {
            Value::Failure => other,
            value => Value::one_of([value.into_success(), other]),
        }
    }

    fn list_method(
        &mut self,
        list: Ordered<Value<'a>>,
        mut arguments: Vec<Argument<'a>>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Value<'a> {
        let name = call.method.to_string();
        let gap = Gap::at(Cause::Value, expr);
        match (name.as_str(), arguments.as_slice()) {
            ("as_slice" | "to_vec", []) => return Value::List(list),
            ("push", [_]) => {
                let variable = plain_variable(&call.receiver);
                let variable = variable.and_then(|name| self.state.get_mut(&name));
                let argument = match variable {
                    Some(Value::List(_)) => arguments.pop(),
                    _ => None,
                };
                if let Some(argument) = argument {
                    let number = self.next_number();
                    let member = self.list_member(&argument);
                    let variable = plain_variable(&call.receiver);
                    let variable = variable.and_then(|name| self.state.get_mut(&name));
                    if let Some(Value::List(list)) = variable {
                        list.push(number, argument.presence, member);
                    }
                    return Value::unknown(Cause::Value);
                }
            }
            _ => {}
        }
        let list = Value::List(list);
        if list.runs_code() || !borrows(&name) {
            self.give_away(&list, gap);
        }
        if !only_reads(&name) {
            self.may_change(&call.receiver, gap);
        }
        let passed = self.give_away_all(&arguments, Cause::Value, expr);
        self.record_apps(&passed);
        self.unknown(Cause::Value, expr)
    }

    fn workspace_method(
        &mut self,
        receiver: Value<'a>,
        mut arguments: Vec<Argument<'a>>,
        call: &'a ExprMethodCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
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
        if receiver.is_builder() && !matches!(receiver, Value::Config(_)) {
            methods.retain(|id| !changes_receiver(index.functions[*id].signature));
        }
        let is_builder = receiver.is_builder();
        let is_worth = is_builder
            || methods
                .iter()
                .any(|method| self.is_worth_running(*method, &arguments));
        let returned = match methods.as_slice() {
            [method] => self.sources.returned_type(*method),
            [] if keeps_type(&name) => ty,
            _ => None,
        };
        if let ([method], true) = (methods.as_slice(), is_worth) {
            let receiver = Argument {
                syntax: &call.receiver,
                value: receiver,
                presence: Presence::Always,
            };
            arguments.insert(0, receiver);
            let values = arguments.into_iter().map(|argument| argument.value);
            let value = self.run(Callee::Function(*method), values.collect(), expr)?;
            return Some(with_type(value, returned));
        }
        Some(self.unmodelled_method(receiver, &arguments, call, expr, returned))
    }

    fn unmodelled_method(
        &mut self,
        receiver: Value<'a>,
        arguments: &[Argument<'a>],
        call: &'a ExprMethodCall,
        expr: &'a Expr,
        returned: Option<std::rc::Rc<super::types::TypeKey>>,
    ) -> Value<'a> {
        let gap = Gap {
            cause: Cause::UnknownMethod,
            syntax: match receiver.receiver() {
                Some(Receiver::App | Receiver::Config) => Syntax::Method(call),
                _ => Syntax::Expression(expr),
            },
        };
        if !only_reads(&call.method.to_string()) {
            self.may_change(&call.receiver, gap);
        }
        let passes_builder = arguments.iter().any(|argument| argument.value.is_builder());
        let cause = match &receiver {
            Value::Unknown(Unknown {
                cause: cause @ (Cause::OutsideWorkspace | Cause::Parameter),
                ..
            }) if !passes_builder => *cause,
            _ => Cause::UnknownMethod,
        };
        let value = self.give_away_all(arguments, cause, expr);
        if receiver.is_builder() {
            if let Value::App(_) = value {
                self.record_apps(&value);
            }
            if let Value::Config(_) = receiver {
                self.give_away(&receiver, gap);
            }
            return self.changed(receiver, gap);
        }
        if receiver.runs_code() {
            self.give_away(&receiver, gap);
        }
        with_type(value, returned)
    }
}

fn has_wrapper_method(value: &Value<'_>, method: WrapperMethod) -> bool {
    match (value, method) {
        (Value::Unknown(_), _) => false,
        (_, WrapperMethod::Unwrap | WrapperMethod::Same) => true,
        (Value::Guard(_) | Value::Config(_), _) => false,
        (Value::List(_), WrapperMethod::Map) => false,
        (value, _) => value.is_builder() || contains_failure(value),
    }
}

fn contains_failure(value: &Value<'_>) -> bool {
    match value {
        Value::Failure => true,
        Value::OneOf(values) => values.iter().any(contains_failure),
        _ => false,
    }
}

fn changes_receiver(signature: &syn::Signature) -> bool {
    match signature.inputs.first() {
        Some(FnArg::Receiver(receiver)) => {
            receiver.reference.is_some() && receiver.mutability.is_some()
        }
        _ => false,
    }
}
