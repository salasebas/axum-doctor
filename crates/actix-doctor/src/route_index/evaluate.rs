use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::{
    Expr, ExprField, ExprMacro, ExprReference, ExprStruct, Macro, Member, Pat, Path, Type, UnOp,
};
use web_doctor_core::rust_rules::{
    is_conditional, is_conditional_expr, is_test_only, is_test_only_expr,
};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::Function;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{Cause, Expression, Presence, Resolved, Service, Unresolved};

use super::bindings::{Binding, State};
use super::calls::effect;
use super::changes::{
    assigned_variables, binds_names, is_assignment, plain_variable, variable_of, Changes,
};
use super::flow::Exits;
use super::models::{macro_model, runs_every_part, MacroModel};
use super::ordered::Ordered;
use super::paths::{constant_text, text, Variables};
use super::sources::{source_text, Sources};
use super::types::{is_trait_object, TypeKey};
use super::unmodelled::{parts_that_run, Gap, Syntax};
use super::values::{Closure, Group, Unknown, Value};

#[derive(Default)]
pub(super) struct Outcome<'a> {
    pub(super) apps: BTreeMap<usize, Group<'a>>,
    pub(super) visited: BTreeSet<usize>,
    pub(super) depends_on_parameter: bool,
}

impl<'a> Outcome<'a> {
    pub(super) fn join(&mut self, later: Self) {
        for (_, app) in later.apps {
            self.add_app(app);
        }
        self.visited.extend(later.visited);
        self.depends_on_parameter |= later.depends_on_parameter;
    }

    fn add_app(&mut self, app: Group<'a>) {
        let version = match self.apps.remove(&app.id) {
            Some(known) => known.join(app),
            None => app,
        };
        self.apps.insert(version.id, version);
    }
}

pub(super) struct Evaluator<'a> {
    pub(super) sources: &'a Sources<'a>,
    pub(super) state: State<'a>,
    pub(super) function: usize,
    pub(super) outcome: Outcome<'a>,
    pub(super) handlers: BTreeSet<usize>,
    pub(super) calls: super::functions::Calls,
    pub(super) exits: Exits<'a>,
    awaited: HashSet<*const Expr>,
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
            awaited: HashSet::new(),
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
            Value::App(app) => self.outcome.add_app(app.clone()),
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
                self.may_return(Value::Failure);
                Some(self.success(value, expr))
            }
            Expr::Await(node) => {
                self.awaited.insert(ungrouped_expression(&node.base));
                self.evaluate(&node.base)
            }
            Expr::Cast(node) => {
                let value = self.evaluate(&node.expr)?;
                Some(if is_trait_object(&node.ty) {
                    value.without_type()
                } else {
                    value
                })
            }
            Expr::Unary(node) if matches!(node.op, UnOp::Deref(_)) => self.evaluate(&node.expr),
            Expr::Async(node) => {
                let captured = self.capture(expr, true);
                Some(self.maybe(|evaluator| Some(evaluator.run_async(&node.block, captured))))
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
            Expr::Closure(node) => Some(Value::Closure(Closure {
                syntax: node,
                function: self.function,
                captured: Rc::from(self.capture(expr, false)),
            })),
            Expr::Assign(node) if is_kept(&node.left, &node.right) => {
                Some(Value::unknown(Cause::Value))
            }
            Expr::Assign(node) => {
                let value = self.evaluate(&node.right)?;
                self.assign(&node.left, value, expr)?;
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
                self.leave_to(node.label.as_ref(), None, true);
                None
            }
            Expr::Let(node) => {
                let value = self.matched(&node.expr, [&*node.pat])?;
                let part = self.unknown(Cause::Value, &node.expr);
                self.match_on(&node.expr, &node.pat, value, &part);
                Some(Value::unknown(Cause::Value))
            }
            Expr::Field(node) => self.field(node, expr),
            Expr::Binary(node) => {
                self.evaluate(&node.left)?;
                if matches!(node.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
                    self.maybe(|evaluator| evaluator.evaluate(&node.right));
                } else {
                    self.evaluate(&node.right)?;
                }
                if is_assignment(&node.op) {
                    self.may_change(&node.left, Gap::at(Cause::Value, expr));
                }
                Some(self.unknown(Cause::Value, expr))
            }
            Expr::Struct(node) => self.structure(node, expr),
            _ if runs_every_part(expr) => {
                for part in parts_that_run(expr) {
                    let value = self.borrowed(part)?;
                    if value.runs_code() {
                        self.give_away(&value, Gap::at(Cause::Value, part));
                    }
                }
                Some(self.unknown(Cause::Value, expr))
            }
            _ => Some(self.assume_worst(expr)),
        }
    }

    fn structure(&mut self, node: &'a ExprStruct, expr: &'a Expr) -> Option<Value<'a>> {
        for field in &node.fields {
            if is_test_only(&field.attrs) {
                continue;
            }
            let value = if is_conditional(&field.attrs) {
                self.maybe(|evaluator| evaluator.evaluate(&field.expr))
            } else {
                self.evaluate(&field.expr)?
            };
            self.give_away(&value, Gap::at(Cause::Value, &field.expr));
        }
        if let Some(rest) = &node.rest {
            let value = self.evaluate(rest)?;
            self.give_away(&value, Gap::at(Cause::Value, rest));
        }
        let ty = self.sources.type_named(self.function, &node.path);
        Some(self.unknown_of_type(Cause::CustomService, expr, ty))
    }

    fn capture(&mut self, syntax: &'a Expr, runs_once: bool) -> Vec<Binding<'a>> {
        let changes = Changes::in_expression(syntax);
        let before = self.state.bindings().to_vec();
        let mut changed: BTreeSet<&String> = changes.replaced.iter().collect();
        changed.extend(changes.pushed.iter().chain(&changes.extended));
        for (name, method) in &changes.called {
            let receiver = self.state.get(name).and_then(Value::receiver);
            let is_consumed = receiver.is_some_and(|receiver| effect(receiver, method).is_some());
            if !is_consumed {
                changed.insert(name);
            }
        }
        for name in changed {
            self.may_change_variable(name, Gap::at(Cause::Value, syntax));
        }
        let mut captured = if runs_once {
            before
        } else {
            self.state.bindings().to_vec()
        };
        for binding in &mut captured {
            if binding.value.holds_app() && !changes.moved.contains(&binding.name) {
                binding.value = Value::unknown(Cause::Value);
            }
        }
        for name in &changes.moved {
            if self.state.get(name).is_some_and(Value::holds_app) {
                self.state.move_out(name);
            }
        }
        captured
    }

    pub(super) fn borrowed(&mut self, expr: &'a Expr) -> Option<Value<'a>> {
        let variable = plain_variable(expr).and_then(|name| self.state.get(&name));
        match variable {
            Some(value) => Some(value.clone()),
            None => self.evaluate(expr),
        }
    }

    pub(super) fn matched<'p>(
        &mut self,
        expr: &'a Expr,
        patterns: impl IntoIterator<Item = &'p Pat>,
    ) -> Option<Value<'a>> {
        if patterns.into_iter().any(binds_names) {
            self.evaluate(expr)
        } else {
            self.borrowed(expr)
        }
    }

    pub(super) fn is_awaited(&self, call: &'a Expr) -> bool {
        self.awaited.contains(&std::ptr::from_ref(call))
    }

    pub(super) fn optional(&mut self, expr: Option<&'a Expr>) -> Option<Value<'a>> {
        match expr {
            Some(expr) => self.evaluate(expr),
            None => Some(Value::unknown(Cause::Value)),
        }
    }

    pub(super) fn may_return(&mut self, value: Value<'a>) {
        let configs = self.state.configs.clone();
        self.exits.returns.push((value, configs));
    }

    pub(super) fn success(&self, value: Value<'a>, expr: &'a Expr) -> Value<'a> {
        match value.into_success() {
            Value::Failure => self.unknown(Cause::Value, expr),
            value => value,
        }
    }

    fn field(&mut self, node: &'a ExprField, expr: &'a Expr) -> Option<Value<'a>> {
        let base = self.borrowed(&node.base)?;
        Some(match (base, &node.member) {
            (Value::List(values), Member::Unnamed(index))
                if values
                    .iter()
                    .all(|(presence, _)| presence == Presence::Always) =>
            {
                let value = values.into_values().into_iter().nth(index.index as usize);
                value.unwrap_or_else(|| self.unknown(Cause::Value, expr))
            }
            (Value::Unknown(base), member) => {
                let cause = match base.cause {
                    Cause::Parameter => Cause::Parameter,
                    _ => Cause::Value,
                };
                let ty = base.ty.and_then(|ty| self.sources.field_type(&ty, member));
                self.unknown_of_type(cause, expr, ty)
            }
            (base, _) => {
                self.give_away(&base, Gap::at(Cause::Value, expr));
                self.unknown(Cause::Value, expr)
            }
        })
    }

    fn reference(&mut self, node: &'a ExprReference, expr: &'a Expr) -> Option<Value<'a>> {
        let value = self.borrowed(&node.expr)?;
        let is_variable = plain_variable(&node.expr).is_some();
        if node.mutability.is_none() {
            if !value.holds_app() {
                return Some(value);
            }
            if !is_variable {
                self.record_apps(&value);
            }
            return Some(self.unknown(Cause::Value, expr));
        }
        let gap = Gap::at(Cause::Value, expr);
        let borrowed = variable_of(&node.expr).filter(|name| self.state.get(name).is_some());
        match (&value, borrowed) {
            (Value::Config(_), _) | (Value::Closure(_) | Value::Functions(_), None) => {
                return Some(value);
            }
            (Value::Closure(_) | Value::Functions(_), Some(name)) => {
                self.lose_variable(&name, gap);
                return Some(self.unknown(Cause::Value, expr));
            }
            _ => {}
        }
        if !is_variable {
            self.give_away(&value, gap);
        }
        self.may_change(&node.expr, gap);
        Some(match value {
            Value::Unknown(unknown) => Value::Unknown(unknown),
            _ => self.unknown(Cause::Value, expr),
        })
    }

    fn assign(&mut self, place: &'a Expr, value: Value<'a>, expr: &'a Expr) -> Option<()> {
        let place = ungrouped_expression(place);
        match (place, value) {
            (Expr::Infer(_), value) => self.record_apps(&value),
            (Expr::Tuple(places), Value::List(values))
                if values.len() == places.elems.len()
                    && !places
                        .elems
                        .iter()
                        .any(|place| matches!(place, Expr::Range(_))) =>
            {
                for (place, value) in places.elems.iter().zip(values.into_values()) {
                    self.assign(place, value, expr)?;
                }
            }
            (place, value) => match plain_variable(place) {
                Some(name) if self.state.get(&name).is_some() => {
                    if let Some(old) = self.state.move_out(&name) {
                        self.record_apps(&old);
                    }
                    self.state.assign(&name, value);
                }
                _ => {
                    let gap = Gap::at(Cause::Value, expr);
                    self.give_away(&value, gap);
                    let old = self.evaluate(place)?;
                    self.record_apps(&old);
                    for name in assigned_variables(place) {
                        self.lose_variable(&name, gap);
                    }
                }
            },
        }
        Some(())
    }

    fn text_or_unknown(&self, expr: &'a Expr) -> Value<'a> {
        match text(expr, self) {
            Some(text) => Value::Text(text.into()),
            None => self.unknown(Cause::Value, expr),
        }
    }

    fn path(&mut self, path: &'a Path, expr: &'a Expr) -> Value<'a> {
        if let Some(name) = path.get_ident() {
            let name = name.to_string();
            if let Some(value) = self.state.get(&name).cloned() {
                if value.holds_app() {
                    self.state.move_out(&name);
                }
                return value;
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
                let is_conditional = is_conditional_expr(syntax);
                let value = if is_conditional {
                    self.maybe(|evaluator| evaluator.evaluate(syntax))
                } else {
                    self.evaluate(syntax)?
                };
                Some(Argument {
                    syntax,
                    value,
                    presence: if is_conditional {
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
        let model = macro_model(call);
        if model == Some(MacroModel::List) {
            let sources = self.sources;
            if let Some(members) = sources.list(self.current().file, call) {
                return self.list(members);
            }
        }
        let gap = Gap {
            cause: Cause::Macro,
            syntax: Syntax::Macro(call),
        };
        let unread = match model {
            Some(MacroModel::Constant) => TokenStream::new(),
            None | Some(MacroModel::List) => call.tokens.clone(),
            Some(_) => self.read_arguments(call, gap),
        };
        self.assume_worst_of(unread.clone(), gap);
        if model == Some(MacroModel::Panics) {
            return None;
        }
        if creates_app(self.sources, self.current(), unread) {
            let unresolved = self.unresolved_at(gap);
            let span = unresolved.span.clone();
            self.record_hidden_app(unresolved, span);
        }
        if matches!(model, Some(MacroModel::Returns | MacroModel::MayReturn)) {
            self.may_return(Value::Failure);
        }
        if model == Some(MacroModel::Returns) {
            return None;
        }
        Some(match expr {
            Some(expr) => match text(expr, self) {
                Some(text) => Value::Text(text.into()),
                None => self.unknown(Cause::Macro, expr),
            },
            None => Value::unknown(Cause::Macro),
        })
    }

    fn read_arguments(&mut self, call: &'a Macro, gap: Gap<'_>) -> TokenStream {
        let sources = self.sources;
        let Some(arguments) = sources.arguments(self.current().file, call) else {
            return call.tokens.clone();
        };
        for syntax in &arguments.expressions {
            let value = self.maybe(|evaluator| evaluator.borrowed(syntax));
            self.give_away(&value, gap);
        }
        for name in &arguments.assigned {
            self.may_change_variable(name, gap);
        }
        arguments.rest.clone()
    }

    pub(super) fn record_hidden_app(&mut self, unresolved: Unresolved, span: SourceSpan) {
        let [id, number] = [self.next_number(), self.next_number()];
        let path = Resolved::Known(String::new());
        let mut app = Group::new(id, self.function, span.clone(), path, span);
        let service = Service::Unresolved(unresolved);
        app.services.push(number, Presence::Always, service);
        self.record_apps(&Value::App(app));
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

fn is_kept(place: &Expr, value: &Expr) -> bool {
    matches!(ungrouped_expression(place), Expr::Infer(_)) && plain_variable(value).is_some()
}

pub(super) fn creates_app(
    sources: &Sources<'_>,
    function: &Function<'_>,
    tokens: TokenStream,
) -> bool {
    let paths = paths_in(tokens);
    paths.iter().any(|path| sources.creates_app(function, path))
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

pub(super) fn first_token(expr: &Expr) -> Span {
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
