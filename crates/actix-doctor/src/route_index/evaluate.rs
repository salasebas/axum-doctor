use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, ExprMacro, ExprReference, Macro, Member, Pat, Path, Type, UnOp};
use web_doctor_core::rust_rules::{is_conditional_expr, is_test_only_expr};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::Function;
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{Cause, Expression, Presence, Resolved, Service, Unresolved};

use super::bindings::State;
use super::calls::Constructor;
use super::changes::{is_assignment, is_reading_macro, names_in, variable_of, Changes};
use super::flow::Exits;
use super::ordered::Ordered;
use super::paths::{constant_text, text, Variables};
use super::sources::{source_text, Sources};
use super::types::TypeKey;
use super::values::{Closure, Group, Unknown, Value};

#[derive(Default)]
pub(super) struct Outcome<'a> {
    pub(super) apps: BTreeMap<usize, Group<'a>>,
    pub(super) visited: BTreeSet<usize>,
    pub(super) depends_on_parameter: bool,
}

pub(super) struct Evaluator<'a> {
    pub(super) sources: &'a Sources<'a>,
    pub(super) state: State<'a>,
    pub(super) function: usize,
    pub(super) outcome: Outcome<'a>,
    pub(super) handlers: BTreeSet<usize>,
    pub(super) calls: super::functions::Calls,
    pub(super) exits: Exits<'a>,
    numbers: usize,
}

#[derive(Clone)]
pub(super) struct Argument<'a> {
    pub(super) syntax: &'a Expr,
    pub(super) value: Value<'a>,
    pub(super) presence: Presence,
}

impl<'a> Evaluator<'a> {
    pub(super) fn new(sources: &'a Sources<'a>) -> Self {
        Self {
            sources,
            state: State::default(),
            function: 0,
            outcome: Outcome::default(),
            handlers: BTreeSet::new(),
            calls: super::functions::Calls::default(),
            exits: Exits::default(),
            numbers: 0,
        }
    }

    pub(super) fn current(&self) -> &'a Function<'a> {
        &self.sources.functions.functions[self.function]
    }

    pub(super) fn next_number(&mut self) -> usize {
        self.numbers += 1;
        self.numbers
    }

    pub(super) fn span(&self, span: Span) -> SourceSpan {
        self.sources.span(self.function, span)
    }

    pub(super) fn start(&self, expr: &Expr) -> SourceSpan {
        self.span(first_token(expr))
    }

    pub(super) fn expression(&self, syntax: &'a Expr) -> Expression<'a> {
        Expression {
            syntax,
            function: self.function,
            presence: Presence::Always,
        }
    }

    pub(super) fn unknown(&self, cause: Cause, syntax: &'a Expr) -> Value<'a> {
        self.unknown_of_type(cause, syntax, None)
    }

    pub(super) fn unknown_of_type(
        &self,
        cause: Cause,
        syntax: &'a Expr,
        ty: Option<Rc<TypeKey>>,
    ) -> Value<'a> {
        Value::Unknown(Unknown {
            cause,
            origin: Some(self.expression(syntax)),
            ty,
        })
    }

    pub(super) fn with_written_type(&self, value: Value<'a>, pat: &Pat) -> Value<'a> {
        match (value, pat) {
            (Value::Unknown(unknown), Pat::Type(pat)) => Value::Unknown(Unknown {
                ty: self.sources.type_of(self.function, &pat.ty).or(unknown.ty),
                ..unknown
            }),
            (value, _) => value,
        }
    }

    pub(super) fn unresolved(
        &mut self,
        cause: Cause,
        origin: Option<Expression<'a>>,
        syntax: &Expr,
    ) -> Unresolved {
        self.outcome.depends_on_parameter |= cause == Cause::Parameter;
        Unresolved {
            span: self.start(syntax),
            cause,
            source: match origin {
                Some(origin) => source_text(origin.syntax),
                None => source_text(syntax),
            },
        }
    }

    pub(super) fn record_apps(&mut self, value: &Value<'a>) {
        match value {
            Value::App(app) => {
                let version = match self.outcome.apps.remove(&app.id) {
                    Some(known) => known.join_version(app.clone()),
                    None => app.clone(),
                };
                self.outcome.apps.insert(app.id, version);
            }
            Value::List(values) => {
                for (_, value) in values.iter() {
                    self.record_apps(value);
                }
            }
            Value::OneOf(values) => {
                for value in values {
                    self.record_apps(value);
                }
            }
            _ => {}
        }
    }

    pub(super) fn evaluate(&mut self, expr: &'a Expr) -> Option<Value<'a>> {
        match expr {
            Expr::Group(node) => self.evaluate(&node.expr),
            Expr::Paren(node) => self.evaluate(&node.expr),
            Expr::Reference(node) => self.reference(node, expr),
            Expr::Try(node) => {
                let value = self.evaluate(&node.expr)?;
                self.may_return();
                (!matches!(value, Value::Failure)).then(|| value.into_success())
            }
            Expr::Await(node) => self.evaluate(&node.base),
            Expr::Cast(node) => self.evaluate(&node.expr),
            Expr::Unary(node) if matches!(node.op, UnOp::Deref(_)) => self.evaluate(&node.expr),
            Expr::Async(node) => {
                self.forget_what_a_closure_changes(expr);
                Some(self.maybe(|evaluator| evaluator.run_async(&node.block)))
            }
            Expr::Block(node) => match &node.label {
                Some(label) => self.labeled_block(label, &node.block),
                None => self.block(&node.block),
            },
            Expr::Const(node) => self.block(&node.block),
            Expr::Unsafe(node) => self.block(&node.block),
            Expr::If(node) => self.if_expression(node),
            Expr::Match(node) => self.match_expression(node),
            Expr::ForLoop(node) => self.for_loop(node, expr),
            Expr::While(node) => self.while_loop(node, expr),
            Expr::Loop(node) => self.endless_loop(node, expr),
            Expr::Tuple(node) => self.list(&node.elems),
            Expr::Array(node) => self.list(&node.elems),
            Expr::Call(node) => self.call(node, expr),
            Expr::MethodCall(_) => self.method_calls(expr),
            Expr::Macro(ExprMacro { mac, .. }) => self.macro_call(mac, Some(expr)),
            Expr::Path(node) => match &node.qself {
                None => Some(self.path(&node.path, expr)),
                Some(owner) => Some(self.qualified_path(&owner.ty, &node.path, expr)),
            },
            Expr::Lit(_) => Some(self.text_or_unknown(expr)),
            Expr::Closure(node) => {
                self.forget_what_a_closure_changes(expr);
                Some(Value::Closure(Closure {
                    syntax: node,
                    function: self.function,
                    captured: Rc::from(self.state.bindings()),
                }))
            }
            Expr::Assign(node) => {
                let value = self.evaluate(&node.right)?;
                self.assign(&node.left, value, expr);
                Some(Value::unknown(Cause::Value))
            }
            Expr::Return(node) => {
                let value = self.optional(node.expr.as_deref())?;
                let configs = self.state.configs.clone();
                self.exits.returns.push((value, configs));
                None
            }
            Expr::Break(node) => self.break_out(node),
            Expr::Continue(node) => {
                self.leave_to(node.label.as_ref(), None);
                None
            }
            Expr::Let(node) => {
                let value = self.evaluate(&node.expr)?;
                self.state
                    .bind_pattern(&node.pat, value, &self.unknown(Cause::Value, &node.expr));
                Some(Value::unknown(Cause::Value))
            }
            Expr::Field(node) => {
                let base = self.evaluate(&node.base)?;
                Some(self.field(base, &node.member, expr))
            }
            Expr::Binary(node) => {
                self.evaluate(&node.left)?;
                if matches!(node.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
                    self.maybe(|evaluator| evaluator.evaluate(&node.right));
                } else {
                    self.evaluate(&node.right)?;
                }
                if is_assignment(&node.op) {
                    self.forget_variable_of(&node.left, Cause::Value, expr);
                }
                Some(self.unknown(Cause::Value, expr))
            }
            Expr::Struct(node) => {
                self.children(expr)?;
                let ty = self.sources.type_named(self.function, &node.path);
                Some(self.unknown_of_type(Cause::CustomService, expr, ty))
            }
            _ => {
                self.children(expr)?;
                Some(self.unknown(Cause::Value, expr))
            }
        }
    }

    fn children(&mut self, expr: &'a Expr) -> Option<()> {
        let mut children = Children(Vec::new());
        visit::visit_expr(&mut children, expr);
        for child in children.0 {
            let value = self.evaluate(child)?;
            self.escape(&value, Cause::Value, child);
        }
        Some(())
    }

    pub(super) fn optional(&mut self, expr: Option<&'a Expr>) -> Option<Value<'a>> {
        match expr {
            Some(expr) => self.evaluate(expr),
            None => Some(Value::unknown(Cause::Value)),
        }
    }

    pub(super) fn may_return(&mut self) {
        let configs = self.state.configs.clone();
        self.exits.returns.push((Value::Failure, configs));
    }

    fn field(&mut self, base: Value<'a>, member: &Member, expr: &'a Expr) -> Value<'a> {
        match (base, member) {
            (Value::List(values), Member::Unnamed(index)) => values
                .into_values()
                .into_iter()
                .nth(index.index as usize)
                .unwrap_or_else(|| self.unknown(Cause::Value, expr)),
            (Value::Unknown(base), member) => {
                let cause = match base.cause {
                    Cause::Parameter => Cause::Parameter,
                    _ => Cause::Value,
                };
                let ty = base.ty.and_then(|ty| self.sources.field_type(&ty, member));
                self.unknown_of_type(cause, expr, ty)
            }
            _ => self.unknown(Cause::Value, expr),
        }
    }

    fn reference(&mut self, node: &'a ExprReference, expr: &'a Expr) -> Option<Value<'a>> {
        let value = self.evaluate(&node.expr)?;
        if node.mutability.is_some() {
            self.forget_variable_of(&node.expr, Cause::Value, expr);
        }
        Some(value)
    }

    fn assign(&mut self, place: &'a Expr, value: Value<'a>, expr: &'a Expr) {
        let mut target = ungrouped_expression(place);
        while let Expr::Unary(node) = target {
            target = ungrouped_expression(&node.expr);
        }
        let name = match target {
            Expr::Path(target) => target.path.get_ident(),
            _ => None,
        };
        let Some(name) = name.map(ToString::to_string) else {
            self.escape(&value, Cause::Value, expr);
            return self.forget_variable_of(place, Cause::Value, expr);
        };
        if let Some(old) = self.state.get(&name).filter(|old| old.holds_app()).cloned() {
            self.record_apps(&old);
        }
        self.state.assign(&name, value);
    }

    pub(super) fn forget_variable_of(&mut self, place: &Expr, cause: Cause, syntax: &Expr) {
        if let Some(name) = variable_of(place) {
            self.forget(&name, cause, syntax);
        }
    }

    fn forget(&mut self, name: &str, cause: Cause, syntax: &Expr) {
        let unresolved = self.unresolved(cause, None, syntax);
        self.forget_as(name, &unresolved);
    }

    fn forget_as(&mut self, name: &str, unresolved: &Unresolved) {
        if let Some(value) = self.state.get(name).cloned() {
            self.record_apps(&value);
            let value = self.changed(value, unresolved);
            if let Some(variable) = self.state.get_mut(name) {
                *variable = value;
            }
        }
    }

    fn changed(&mut self, value: Value<'a>, unresolved: &Unresolved) -> Value<'a> {
        match value {
            Value::Config(_) => value,
            Value::App(mut app) => {
                app.make_conditional();
                let number = self.next_number();
                let service = Service::Unresolved(unresolved.clone());
                app.services.push(number, Presence::Always, service);
                Value::App(app)
            }
            Value::OneOf(values) => {
                let values = values.into_iter();
                let changed: Vec<_> = values
                    .map(|value| self.changed(value, unresolved))
                    .collect();
                Value::one_of(changed)
            }
            Value::Unknown(unknown) => Value::Unknown(Unknown {
                origin: None,
                ..unknown
            }),
            value if value.is_builder() => Value::one_of([value, Value::unknown(unresolved.cause)]),
            _ => Value::unknown(unresolved.cause),
        }
    }

    fn forget_what_a_closure_changes(&mut self, syntax: &Expr) {
        let changes = Changes::in_expression(syntax);
        for name in &changes.replaced {
            self.forget(name, Cause::Value, syntax);
        }
        for name in changes.called.iter().chain(&changes.pushed) {
            if matches!(
                self.state.get(name),
                Some(Value::List(_) | Value::Text(_) | Value::OneOf(_))
            ) {
                self.forget(name, Cause::Value, syntax);
            }
        }
    }

    pub(super) fn forget_what_a_loop_changes(&mut self, changes: &Changes, syntax: &Expr) {
        for name in changes.replaced.iter().chain(&changes.called) {
            let is_followed = self
                .state
                .get(name)
                .is_none_or(|value| value.is_builder() || matches!(value, Value::List(_)));
            if !is_followed {
                self.forget(name, Cause::Value, syntax);
            }
        }
    }

    fn text_or_unknown(&self, expr: &'a Expr) -> Value<'a> {
        match text(expr, self) {
            Some(text) => Value::Text(text.into()),
            None => self.unknown(Cause::Value, expr),
        }
    }

    fn path(&mut self, path: &'a Path, expr: &'a Expr) -> Value<'a> {
        if let Some(name) = path.get_ident() {
            if let Some(value) = self.state.get(&name.to_string()) {
                return value.clone();
            }
            if name == "None" {
                return Value::Failure;
            }
        }
        match self.sources.resolve(self.function, path) {
            Ok(functions) => Value::Functions(functions),
            Err(cause) => match text(expr, self) {
                Some(text) if cause != Cause::SeveralFunctions => Value::Text(text.into()),
                _ => {
                    let ty = self.sources.type_of_path(self.function, path);
                    self.unknown_of_type(cause, expr, ty)
                }
            },
        }
    }

    fn qualified_path(&mut self, owner: &Type, path: &'a Path, expr: &'a Expr) -> Value<'a> {
        let (Type::Path(owner), Some(name)) = (owner, path.segments.last()) else {
            return self.unknown(Cause::Value, expr);
        };
        let mut path = owner.path.clone();
        path.segments.push(name.clone());
        match self.sources.resolve(self.function, &path) {
            Ok(functions) => Value::Functions(functions),
            Err(cause) => self.unknown(cause, expr),
        }
    }

    pub(super) fn arguments(
        &mut self,
        syntax: impl IntoIterator<Item = &'a Expr>,
    ) -> Option<Vec<Argument<'a>>> {
        syntax
            .into_iter()
            .filter(|syntax| !is_test_only_expr(syntax))
            .map(|syntax| {
                Some(Argument {
                    syntax,
                    value: self.evaluate(syntax)?,
                    presence: if is_conditional_expr(syntax) {
                        Presence::Conditional
                    } else {
                        Presence::Always
                    },
                })
            })
            .collect()
    }

    fn list(&mut self, members: impl IntoIterator<Item = &'a Expr>) -> Option<Value<'a>> {
        let mut list = Ordered::default();
        for member in self.arguments(members)? {
            let value = self.list_member(&member);
            let number = self.next_number();
            list.push(number, member.presence, value);
        }
        Some(Value::List(list))
    }

    pub(super) fn list_member(&self, member: &Argument<'a>) -> Value<'a> {
        match &member.value {
            Value::Unknown(unknown) if unknown.origin.is_none() => {
                self.unknown_of_type(unknown.cause, member.syntax, unknown.ty.clone())
            }
            value => value.clone(),
        }
    }

    pub(super) fn macro_call(
        &mut self,
        call: &'a Macro,
        expr: Option<&'a Expr>,
    ) -> Option<Value<'a>> {
        let name = last_segment(&call.path);
        match name.as_str() {
            "services" | "vec" => {
                let sources = self.sources;
                if let Some(members) = sources.list(self.current().file, call) {
                    return self.list(members);
                }
            }
            "panic" | "todo" | "unimplemented" | "unreachable" => return None,
            _ => {}
        }
        self.mark_macro(call);
        match name.as_str() {
            "bail" => {
                self.may_return();
                return None;
            }
            "ensure" => self.may_return(),
            _ => {}
        }
        Some(match expr {
            Some(expr) => match text(expr, self) {
                Some(text) => Value::Text(text.into()),
                None => self.unknown(Cause::Macro, expr),
            },
            None => Value::unknown(Cause::Macro),
        })
    }

    fn mark_macro(&mut self, call: &'a Macro) {
        let unresolved = Unresolved {
            span: self.span(call.path.span()),
            cause: Cause::Macro,
            source: source_text(call),
        };
        for name in names_in(call.tokens.clone()) {
            match self.state.get(&name) {
                Some(Value::Config(config)) => {
                    let config = *config;
                    self.add_unresolved_service(config, unresolved.clone());
                }
                Some(_) if !is_reading_macro(call) => self.forget_as(&name, &unresolved),
                _ => {}
            }
        }
        if creates_app(self.sources, self.current(), call) {
            let [id, number] = [self.next_number(), self.next_number()];
            let span = unresolved.span.clone();
            let path = Resolved::Known(String::new());
            let mut app = Group::new(id, self.function, span.clone(), path, span);
            let service = Service::Unresolved(unresolved);
            app.services.push(number, Presence::Always, service);
            self.record_apps(&Value::App(app));
        }
    }
}

impl Variables for Evaluator<'_> {
    fn text(&self, path: &Path) -> Option<String> {
        let variable = path
            .get_ident()
            .and_then(|name| self.state.get(&name.to_string()));
        match variable {
            Some(Value::Text(text)) => Some(text.to_string()),
            Some(_) => None,
            None => constant_text(self.sources, self.function, path),
        }
    }
}

struct Children<'a>(Vec<&'a Expr>);

impl<'a> Visit<'a> for Children<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        self.0.push(expr);
    }
}

pub(super) fn creates_app(sources: &Sources<'_>, function: &Function<'_>, call: &Macro) -> bool {
    paths_in(call.tokens.clone()).iter().any(|path| {
        matches!(
            sources.constructor(function, path),
            Some(Constructor::App | Constructor::Server)
        )
    })
}

fn paths_in(tokens: TokenStream) -> Vec<Path> {
    let mut paths = Vec::new();
    let mut path: Option<Path> = None;
    let mut colons = 0;
    for token in tokens {
        match token {
            TokenTree::Ident(name) => {
                match &mut path {
                    Some(path) if colons == 2 => path.segments.push(name.into()),
                    _ => paths.extend(path.replace(name.into())),
                }
                colons = 0;
            }
            TokenTree::Punct(punct) if punct.as_char() == ':' => colons += 1,
            token => {
                paths.extend(path.take());
                colons = 0;
                if let TokenTree::Group(group) = token {
                    paths.extend(paths_in(group.stream()));
                }
            }
        }
    }
    paths.extend(path);
    paths.retain(|path| path.segments.len() > 1);
    paths
}

fn first_token(expr: &Expr) -> Span {
    let mut expr = expr;
    loop {
        expr = match expr {
            Expr::Await(node) => &node.base,
            Expr::Call(node) => &node.func,
            Expr::Field(node) => &node.base,
            Expr::MethodCall(node) => &node.receiver,
            Expr::Try(node) => &node.expr,
            expr => return expr.span(),
        };
    }
}
