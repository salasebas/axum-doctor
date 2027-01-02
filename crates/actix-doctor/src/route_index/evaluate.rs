//! Follows the values of a function in the order its statements run.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::{
    Block, Expr, ExprForLoop, ExprIf, ExprMacro, ExprMatch, ExprWhile, Item, Local, Macro, Member,
    Path, Stmt, Type, UnOp,
};
use web_doctor_core::rust_rules::{
    is_conditional_expr, is_conditional_statement, is_test_only_expr,
};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::{is_test_statement, production_arms, Function};
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::services::{Cause, Expression, Presence, Unresolved};

use super::bindings::{values, State};
use super::paths::{constant_text, text, Variables};
use super::sources::{source_text, Sources};
use super::values::{Closure, Group, Unknown, Value};

/// What running one function found.
#[derive(Default)]
pub(super) struct Outcome<'a> {
    /// The latest state of each app, by its group.
    pub(super) apps: BTreeMap<usize, Group<'a>>,
    pub(super) visited: BTreeSet<usize>,
    /// Whether a parameter left something unresolved that a caller could tell.
    pub(super) depends_on_parameter: bool,
}

/// `None` in place of a value means that control does not go on.
pub(super) struct Evaluator<'a> {
    pub(super) sources: &'a Sources<'a>,
    pub(super) state: State<'a>,
    /// The function whose names the current syntax uses.
    pub(super) function: usize,
    pub(super) outcome: Outcome<'a>,
    pub(super) handlers: BTreeSet<usize>,
    pub(super) calls: super::functions::Calls,
    pub(super) returns: Vec<(Value<'a>, Vec<Group<'a>>)>,
    pub(super) loop_exits: Vec<State<'a>>,
    numbers: usize,
}

pub(super) struct Argument<'a> {
    pub(super) syntax: &'a Expr,
    pub(super) value: Value<'a>,
}

struct Fork<'a> {
    start: State<'a>,
    ends: Vec<State<'a>>,
    values: Vec<Value<'a>>,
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
            returns: Vec::new(),
            loop_exits: Vec::new(),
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
        Value::Unknown(Unknown {
            cause,
            origin: Some(self.expression(syntax)),
        })
    }

    /// Describes a registration at `syntax` whose value is not known.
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

    /// Keeps an app that the code stops changing.
    pub(super) fn record_apps(&mut self, value: &Value<'a>) {
        match value {
            Value::App(app) => {
                let known = self.outcome.apps.get(&app.id);
                if known.is_none_or(|known| known.services.len() <= app.services.len()) {
                    self.outcome.apps.insert(app.id, app.clone());
                }
            }
            Value::List(values) | Value::OneOf(values) => {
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
            Expr::Reference(node) => self.evaluate(&node.expr),
            Expr::Try(node) => self.evaluate(&node.expr),
            Expr::Await(node) => self.evaluate(&node.base),
            Expr::Cast(node) => self.evaluate(&node.expr),
            Expr::Unary(node) if matches!(node.op, UnOp::Deref(_)) => self.evaluate(&node.expr),
            Expr::Async(node) => self.block(&node.block),
            Expr::Block(node) => self.block(&node.block),
            Expr::Const(node) => self.block(&node.block),
            Expr::Unsafe(node) => self.block(&node.block),
            Expr::If(node) => self.if_expression(node),
            Expr::Match(node) => self.match_expression(node),
            Expr::ForLoop(node) => self.for_loop(node),
            Expr::While(node) => self.while_loop(node),
            Expr::Loop(node) => {
                self.repeat(|evaluator| evaluator.block(&node.body))?;
                Some(Value::unknown(Cause::Value))
            }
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
                captured: Rc::from(self.state.bindings()),
            })),
            Expr::Assign(node) => {
                let value = self.evaluate(&node.right)?;
                if let Expr::Path(target) = assigned(&node.left) {
                    if let Some(name) = target.path.get_ident() {
                        self.state.assign(&name.to_string(), value);
                    }
                }
                Some(Value::unknown(Cause::Value))
            }
            Expr::Return(node) => {
                let value = self.optional(node.expr.as_deref())?;
                self.returns.push((value, self.state.configs.clone()));
                None
            }
            Expr::Break(node) => {
                self.optional(node.expr.as_deref())?;
                self.loop_exits.push(self.state.clone());
                None
            }
            Expr::Continue(_) => {
                self.loop_exits.push(self.state.clone());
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
                match (base, &node.member) {
                    (Value::List(values), Member::Unnamed(index)) => values
                        .into_iter()
                        .nth(index.index as usize)
                        .or_else(|| Some(self.unknown(Cause::Value, expr))),
                    (Value::Unknown(base), _) if base.cause == Cause::Parameter => {
                        Some(self.unknown(Cause::Parameter, expr))
                    }
                    _ => Some(self.unknown(Cause::Value, expr)),
                }
            }
            Expr::Struct(node) => {
                for field in &node.fields {
                    let value = self.evaluate(&field.expr)?;
                    self.escape(&value, Cause::Value, &field.expr);
                }
                Some(self.unknown(Cause::CustomService, expr))
            }
            Expr::Binary(node) => {
                self.evaluate(&node.left)?;
                self.evaluate(&node.right)?;
                Some(self.unknown(Cause::Value, expr))
            }
            Expr::Index(node) => {
                self.evaluate(&node.expr)?;
                Some(self.unknown(Cause::Value, expr))
            }
            _ => Some(self.unknown(Cause::Value, expr)),
        }
    }

    fn optional(&mut self, expr: Option<&'a Expr>) -> Option<Value<'a>> {
        match expr {
            Some(expr) => self.evaluate(expr),
            None => Some(Value::unknown(Cause::Value)),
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
        }
        match self.resolve(path) {
            Ok(functions) => Value::Functions(functions),
            Err(Cause::SeveralFunctions) => self.unknown(Cause::SeveralFunctions, expr),
            Err(cause) => match text(expr, self) {
                Some(text) => Value::Text(text.into()),
                None => self.unknown(cause, expr),
            },
        }
    }

    /// `<Type as Trait>::function`.
    fn qualified_path(&mut self, owner: &Type, path: &'a Path, expr: &'a Expr) -> Value<'a> {
        let (Type::Path(owner), Some(name)) = (owner, path.segments.last()) else {
            return self.unknown(Cause::Value, expr);
        };
        let mut path = owner.path.clone();
        path.segments.push(name.clone());
        match self.resolve(&path) {
            Ok(functions) => Value::Functions(functions),
            Err(cause) => self.unknown(cause, expr),
        }
    }

    /// Values behind `cfg` are wrapped, because the list may not have them.
    pub(super) fn arguments(
        &mut self,
        syntax: impl IntoIterator<Item = &'a Expr>,
    ) -> Option<Vec<Argument<'a>>> {
        syntax
            .into_iter()
            .filter(|syntax| !is_test_only_expr(syntax))
            .map(|syntax| {
                let value = self.evaluate(syntax)?;
                let value = if is_conditional_expr(syntax) {
                    Value::OneOf(vec![value])
                } else {
                    value
                };
                Some(Argument { syntax, value })
            })
            .collect()
    }

    fn list(&mut self, members: impl IntoIterator<Item = &'a Expr>) -> Option<Value<'a>> {
        let members = self.arguments(members)?;
        Some(Value::List(
            members
                .into_iter()
                .map(|member| match member.value {
                    Value::Unknown(unknown) if unknown.origin.is_none() => {
                        self.unknown(unknown.cause, member.syntax)
                    }
                    value => value,
                })
                .collect(),
        ))
    }

    fn macro_call(&mut self, call: &'a Macro, expr: Option<&'a Expr>) -> Option<Value<'a>> {
        match last_segment(&call.path).as_str() {
            "services" | "vec" => {
                let sources = self.sources;
                if let Some(members) = sources.list(self.current().file, call) {
                    return self.list(members);
                }
            }
            "panic" | "todo" | "unimplemented" | "unreachable" => return None,
            _ => {}
        }
        for name in names_in(call.tokens.clone()) {
            if let Some(Value::Config(config)) = self.state.get(&name) {
                let config = *config;
                let unresolved = Unresolved {
                    span: self.span(call.path.span()),
                    cause: Cause::Macro,
                    source: source_text(call),
                };
                self.add_unresolved_service(config, unresolved);
            }
        }
        Some(match expr {
            Some(expr) => match text(expr, self) {
                Some(text) => Value::Text(text.into()),
                None => self.unknown(Cause::Macro, expr),
            },
            None => Value::unknown(Cause::Macro),
        })
    }

    pub(super) fn block(&mut self, block: &'a Block) -> Option<Value<'a>> {
        let count = self.state.bindings().len();
        let value = self.statements(&block.stmts);
        self.leave_block(count);
        value
    }

    fn leave_block(&mut self, count: usize) {
        let dropped = self.state.bindings().get(count..).unwrap_or_default();
        let apps = values(dropped)
            .filter(|value| matches!(value, Value::App(_)))
            .cloned()
            .collect::<Vec<_>>();
        for app in apps {
            self.record_apps(&app);
        }
        self.state.leave_block(count);
    }

    fn statements(&mut self, statements: &'a [Stmt]) -> Option<Value<'a>> {
        for statement in statements {
            let (name, value) = match statement {
                Stmt::Item(Item::Const(item)) => (&item.ident, &item.expr),
                Stmt::Item(Item::Static(item)) => (&item.ident, &item.expr),
                _ => continue,
            };
            let value = self.evaluate(value)?;
            self.state.bind(name.to_string(), value);
        }
        let mut result = Vec::new();
        for statement in statements.iter().filter(|item| !is_test_statement(item)) {
            let is_conditional = is_conditional_statement(statement);
            if !is_conditional {
                result.clear();
            }
            let value = if is_conditional {
                self.maybe(|evaluator| evaluator.statement(statement))
            } else {
                self.statement(statement)?
            };
            if matches!(statement, Stmt::Expr(_, None)) {
                result.push(value);
            } else {
                self.record_apps(&value);
            }
        }
        Some(Value::one_of(result))
    }

    fn statement(&mut self, statement: &'a Stmt) -> Option<Value<'a>> {
        match statement {
            Stmt::Local(local) => {
                self.local(local)?;
                Some(Value::unknown(Cause::Value))
            }
            Stmt::Expr(expr, _) => self.evaluate(expr),
            Stmt::Macro(statement) => self.macro_call(&statement.mac, None),
            Stmt::Item(_) => Some(Value::unknown(Cause::Value)),
        }
    }

    fn local(&mut self, local: &'a Local) -> Option<()> {
        let Some(init) = &local.init else {
            let value = Value::unknown(Cause::Value);
            self.state.bind_pattern(&local.pat, value.clone(), &value);
            return Some(());
        };
        let value = self.evaluate(&init.expr)?;
        if let Some((_, otherwise)) = &init.diverge {
            let start = self.state.clone();
            self.evaluate(otherwise);
            self.state = start;
        }
        let part = self.unknown(Cause::Value, &init.expr);
        self.state.bind_pattern(&local.pat, value, &part);
        Some(())
    }

    /// Runs code that may not run, and makes what it adds conditional.
    pub(super) fn maybe(&mut self, run: impl FnOnce(&mut Self) -> Option<Value<'a>>) -> Value<'a> {
        let start = self.state.clone();
        let value = run(self);
        let end = std::mem::replace(&mut self.state, start);
        if value.is_some() {
            let start = std::mem::take(&mut self.state);
            self.state = State::join(vec![start, end]).unwrap_or_default();
        }
        value.unwrap_or_else(|| Value::unknown(Cause::Value))
    }

    fn repeat(&mut self, run: impl FnOnce(&mut Self) -> Option<Value<'a>>) -> Option<()> {
        let outer_exits = std::mem::take(&mut self.loop_exits);
        let count = self.state.bindings().len();
        let mut ends = vec![self.state.clone()];
        let end = run(self).map(|_| std::mem::take(&mut self.state));
        ends.extend(end);
        ends.extend(std::mem::replace(&mut self.loop_exits, outer_exits));
        for end in &mut ends {
            end.leave_block(count);
        }
        self.state = State::join(ends)?;
        Some(())
    }

    fn for_loop(&mut self, node: &'a ExprForLoop) -> Option<Value<'a>> {
        self.evaluate(&node.expr)?;
        let item = self.unknown(Cause::Value, &node.expr);
        self.repeat(|evaluator| {
            evaluator.state.bind_pattern(&node.pat, item.clone(), &item);
            evaluator.block(&node.body)
        })?;
        Some(Value::unknown(Cause::Value))
    }

    fn while_loop(&mut self, node: &'a ExprWhile) -> Option<Value<'a>> {
        self.repeat(|evaluator| {
            evaluator.evaluate(&node.cond)?;
            evaluator.block(&node.body)
        })?;
        Some(Value::unknown(Cause::Value))
    }

    fn if_expression(&mut self, node: &'a ExprIf) -> Option<Value<'a>> {
        let mut fork = self.fork();
        fork.run(self, |evaluator| {
            let count = evaluator.state.bindings().len();
            evaluator.evaluate(&node.cond)?;
            let value = evaluator.block(&node.then_branch);
            evaluator.leave_block(count);
            value
        });
        fork.run(self, |evaluator| {
            evaluator.optional(node.else_branch.as_ref().map(|(_, expr)| expr.as_ref()))
        });
        fork.finish(self)
    }

    fn match_expression(&mut self, node: &'a ExprMatch) -> Option<Value<'a>> {
        let value = self.evaluate(&node.expr)?;
        let part = self.unknown(Cause::Value, &node.expr);
        let mut fork = self.fork();
        for arm in production_arms(node) {
            fork.run(self, |evaluator| {
                let count = evaluator.state.bindings().len();
                evaluator.state.bind_pattern(&arm.pat, value.clone(), &part);
                if let Some((_, guard)) = &arm.guard {
                    evaluator.evaluate(guard)?;
                }
                let value = evaluator.evaluate(&arm.body);
                evaluator.leave_block(count);
                value
            });
        }
        fork.finish(self)
    }

    /// Runs one of several functions, depending on `cfg` or a branch.
    pub(super) fn each<T>(
        &mut self,
        alternatives: impl IntoIterator<Item = T>,
        mut run: impl FnMut(&mut Self, T) -> Option<Value<'a>>,
    ) -> Option<Value<'a>> {
        let mut fork = self.fork();
        for alternative in alternatives {
            fork.run(self, |evaluator| run(evaluator, alternative));
        }
        fork.finish(self)
    }

    fn fork(&mut self) -> Fork<'a> {
        Fork {
            start: self.state.clone(),
            ends: Vec::new(),
            values: Vec::new(),
        }
    }
}

impl<'a> Fork<'a> {
    fn run(
        &mut self,
        evaluator: &mut Evaluator<'a>,
        branch: impl FnOnce(&mut Evaluator<'a>) -> Option<Value<'a>>,
    ) {
        evaluator.state = self.start.clone();
        if let Some(value) = branch(evaluator) {
            self.ends.push(std::mem::take(&mut evaluator.state));
            self.values.push(value);
        }
    }

    fn finish(self, evaluator: &mut Evaluator<'a>) -> Option<Value<'a>> {
        let Some(state) = State::join(self.ends) else {
            evaluator.state = self.start;
            return None;
        };
        evaluator.state = state;
        self.values.into_iter().reduce(Value::join)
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
            None => constant_text(self.sources, self.current(), path),
        }
    }
}

fn assigned(expr: &Expr) -> &Expr {
    match ungrouped_expression(expr) {
        Expr::Unary(node) => assigned(&node.expr),
        expr => expr,
    }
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

fn names_in(tokens: TokenStream) -> Vec<String> {
    let mut names = Vec::new();
    for token in tokens {
        match token {
            TokenTree::Ident(name) => names.push(name.to_string()),
            TokenTree::Group(group) => names.extend(names_in(group.stream())),
            TokenTree::Literal(_) | TokenTree::Punct(_) => {}
        }
    }
    names
}
