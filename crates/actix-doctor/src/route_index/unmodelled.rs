//! The worst case, for all code that `models.rs` and the evaluator do not describe.
//!
//! Such code can leave the function, replace every variable that it can change, and use what it
//! receives at once, later, several times or never.

use proc_macro2::{Span, TokenStream};
use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, ExprMethodCall, Macro, Pat};

use crate::routing::services::{Cause, Presence, Service, Unresolved};

use super::changes::{variable_of, Changes};
use super::evaluate::{first_token, Argument, Evaluator};
use super::models::{macro_model, TokenEffects};
use super::sources::source_text;
use super::values::{Closure, Group, Unknown, Value};

#[derive(Clone, Copy)]
pub(super) enum Syntax<'e> {
    Expression(&'e Expr),
    Macro(&'e Macro),
    Method(&'e ExprMethodCall),
    Pattern(&'e Pat),
}

#[derive(Clone, Copy)]
pub(super) struct Gap<'e> {
    pub(super) cause: Cause,
    pub(super) syntax: Syntax<'e>,
}

impl<'e> Gap<'e> {
    pub(super) fn at(cause: Cause, syntax: &'e Expr) -> Self {
        Self {
            cause,
            syntax: Syntax::Expression(syntax),
        }
    }

    fn span(self) -> Span {
        match self.syntax {
            Syntax::Expression(syntax) => first_token(syntax),
            Syntax::Macro(syntax) => syntax.path.span(),
            Syntax::Method(syntax) => syntax.method.span(),
            Syntax::Pattern(syntax) => syntax.span(),
        }
    }

    fn source(self) -> String {
        match self.syntax {
            Syntax::Expression(syntax) => source_text(syntax),
            Syntax::Macro(syntax) => source_text(syntax),
            Syntax::Method(syntax) => method_text(syntax),
            Syntax::Pattern(syntax) => source_text(syntax),
        }
    }
}

impl<'a> Evaluator<'a> {
    pub(super) fn unresolved_at(&mut self, gap: Gap<'_>) -> Unresolved {
        self.outcome.depends_on_parameter |= gap.cause == Cause::Parameter;
        Unresolved {
            span: self.span(gap.span()),
            cause: gap.cause,
            source: gap.source(),
        }
    }

    pub(super) fn assume_worst(&mut self, expr: &'a Expr) -> Value<'a> {
        let gap = Gap::at(Cause::Value, expr);
        for part in parts_that_run(expr) {
            let value = self.maybe(|evaluator| evaluator.evaluate(part));
            self.give_away(&value, gap);
        }
        self.assume_worst_of(expr.to_token_stream(), gap);
        self.unknown(Cause::Value, expr)
    }

    pub(super) fn assume_worst_of(&mut self, tokens: TokenStream, gap: Gap<'_>) {
        let effects = TokenEffects::of(tokens);
        let may_hide_a_return = match gap.syntax {
            Syntax::Macro(call) => macro_model(call).is_none(),
            _ => false,
        };
        if effects.may_break {
            self.may_break();
        }
        for name in &effects.names {
            self.lose_variable(name, gap);
        }
        if may_hide_a_return || effects.may_return {
            let values = self.state.bindings().iter().map(|binding| &binding.value);
            let apps: Vec<_> = values.filter(|value| value.holds_app()).cloned().collect();
            for value in apps.into_iter().chain([Value::unknown(gap.cause)]) {
                self.may_return(value);
            }
        }
    }

    pub(super) fn give_away(&mut self, value: &Value<'a>, gap: Gap<'_>) {
        match value {
            Value::Config(config) => {
                let unresolved = self.unresolved_at(gap);
                self.add_unresolved_service(*config, unresolved);
            }
            Value::Closure(closure) if self.calls.is_exhausted() => {
                self.give_away_captured(closure, gap);
            }
            Value::Closure(closure) => {
                let syntax = &closure.syntax.body;
                let result =
                    self.maybe(|evaluator| evaluator.call_closure(closure, Vec::new(), syntax));
                self.give_away(&result, gap);
            }
            Value::List(values) => {
                for (_, value) in values.iter() {
                    self.give_away(value, gap);
                }
            }
            Value::OneOf(values) => {
                for value in values {
                    self.give_away(value, gap);
                }
            }
            Value::App(app) => {
                let app = self.with_unresolved(app.clone(), gap);
                self.record_apps(&Value::App(app));
            }
            _ => {}
        }
    }

    /// Actix has no method that removes an entry, so code that owns an app can only add more.
    fn with_unresolved(&mut self, mut app: Group<'a>, gap: Gap<'_>) -> Group<'a> {
        let service = Service::Unresolved(self.unresolved_at(gap));
        app.services
            .push(self.next_number(), Presence::Always, service);
        app
    }

    pub(super) fn give_away_captured(&mut self, closure: &Closure<'a>, gap: Gap<'_>) {
        let used = Changes::in_expression(&closure.syntax.body).used;
        for name in used {
            let captured = closure.captured.iter().rev();
            let mut captured = captured.filter(|binding| binding.name == name);
            if let Some(binding) = captured.next() {
                match &binding.value {
                    Value::Closure(inner) => self.give_away_captured(inner, gap),
                    value => self.give_away(value, gap),
                }
            }
        }
    }

    pub(super) fn give_away_all(
        &mut self,
        arguments: &[Argument<'a>],
        cause: Cause,
        expr: &'a Expr,
    ) -> Value<'a> {
        let gap = Gap::at(cause, expr);
        let mut passed = None;
        for argument in arguments {
            match &argument.value {
                Value::App(app) if passed.is_none() => passed = Some(app.clone()),
                value => self.give_away(value, gap),
            }
        }
        match passed {
            Some(app) => {
                let mut app = self.with_unresolved(app, gap);
                app.may_be_another = true;
                Value::App(app)
            }
            None => self.unknown(cause, expr),
        }
    }

    pub(super) fn may_change(&mut self, place: &Expr, gap: Gap<'_>) {
        if let Some(name) = variable_of(place) {
            self.may_change_variable(&name, gap);
        }
    }

    pub(super) fn may_change_variable(&mut self, name: &str, gap: Gap<'_>) {
        let is_config = matches!(self.state.get(name), Some(Value::Config(_)));
        if self.state.is_mutable(name) && !is_config {
            self.lose_variable(name, gap);
        }
    }

    pub(super) fn lose_variable(&mut self, name: &str, gap: Gap<'_>) {
        let Some(value) = self.state.get(name).cloned() else {
            return;
        };
        let value = match value {
            Value::Config(_) => return self.give_away(&value, gap),
            value => self.changed(value, gap),
        };
        self.state.assign(name, value);
    }

    pub(super) fn changed(&mut self, value: Value<'a>, gap: Gap<'_>) -> Value<'a> {
        match value {
            Value::Config(_) => value,
            Value::App(mut app) => {
                app.make_conditional();
                Value::App(self.with_unresolved(app, gap))
            }
            Value::OneOf(values) => {
                let values = values.into_iter();
                let changed: Vec<_> = values.map(|value| self.changed(value, gap)).collect();
                Value::one_of(changed)
            }
            Value::Unknown(unknown) => Value::Unknown(Unknown {
                origin: None,
                ..unknown
            }),
            value => {
                let unknown = Value::unknown(gap.cause);
                if value.runs_code() {
                    self.give_away(&value, gap);
                    unknown
                } else if value.is_builder() {
                    Value::one_of([value, unknown])
                } else {
                    unknown
                }
            }
        }
    }
}

pub(super) fn parts_that_run(expr: &Expr) -> Vec<&Expr> {
    struct Parts<'a>(Vec<&'a Expr>);

    impl<'a> Visit<'a> for Parts<'a> {
        fn visit_expr(&mut self, expr: &'a Expr) {
            self.0.push(expr);
        }
    }

    let mut parts = Parts(Vec::new());
    visit::visit_expr(&mut parts, expr);
    parts.0
}

pub(super) fn method_text(call: &ExprMethodCall) -> String {
    let arguments = call.args.iter().map(source_text).collect::<Vec<_>>();
    format!(".{}({})", call.method, arguments.join(", "))
}
