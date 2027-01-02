use syn::{Block, ExprBreak, ExprIf, ExprMatch, Item, Label, Lifetime, Local, Pat, Stmt};
use web_doctor_core::rust_rules::{is_conditional, is_conditional_statement};
use web_doctor_engine::functions::{is_test_statement, production_arms};

use crate::routing::services::Cause;

use super::bindings::State;
use super::changes::{binds_names, identifiers_of, plain_variable};
use super::evaluate::Evaluator;
use super::values::{Group, Value};

#[derive(Default)]
pub(super) struct Exits<'a> {
    pub(super) returns: Vec<(Value<'a>, Vec<Group<'a>>)>,
    frames: Vec<Frame>,
    pub(super) breaks: Vec<Break<'a>>,
}

impl Exits<'_> {
    pub(super) fn count(&self) -> (usize, usize) {
        (self.returns.len(), self.breaks.len())
    }

    pub(super) fn truncate(&mut self, (returns, breaks): (usize, usize)) {
        self.returns.truncate(returns);
        self.breaks.truncate(breaks);
    }
}

struct Frame {
    label: Option<String>,
    is_loop: bool,
}

pub(super) struct Break<'a> {
    frame: usize,
    pub(super) is_next_turn: bool,
    pub(super) value: Option<Value<'a>>,
    pub(super) state: State<'a>,
}

struct Fork<'a> {
    start: State<'a>,
    ends: Vec<State<'a>>,
    values: Vec<Value<'a>>,
}

impl<'a> Evaluator<'a> {
    pub(super) fn block(&mut self, block: &'a Block) -> Option<Value<'a>> {
        let count = self.state.bindings().len();
        let value = self.statements(&block.stmts);
        self.leave_block(count);
        value
    }

    pub(super) fn labeled_block(&mut self, label: &Label, block: &'a Block) -> Option<Value<'a>> {
        let count = self.state.bindings().len();
        let mut fork = self.fork();
        self.enter_frame(Some(label), false);
        fork.run(self, |evaluator| evaluator.block(block));
        for end in self.leave_frame() {
            fork.run(self, |evaluator| {
                evaluator.state = end.state;
                evaluator.leave_block(count);
                Some(end.value.unwrap_or_else(|| Value::unknown(Cause::Value)))
            });
        }
        fork.finish(self)
    }

    pub(super) fn enter_frame(&mut self, label: Option<&Label>, is_loop: bool) {
        self.exits.frames.push(Frame {
            label: label.map(|label| name_of(&label.name)),
            is_loop,
        });
    }

    pub(super) fn leave_frame(&mut self) -> Vec<Break<'a>> {
        self.exits.frames.pop();
        let frame = self.exits.frames.len();
        let breaks = std::mem::take(&mut self.exits.breaks);
        let (inner, outer) = breaks.into_iter().partition(|exit| exit.frame == frame);
        self.exits.breaks = outer;
        inner
    }

    pub(super) fn leave_block(&mut self, count: usize) {
        let dropped = self.state.bindings().get(count..).unwrap_or_default();
        let apps = dropped
            .iter()
            .map(|binding| &binding.value)
            .filter(|value| value.holds_app())
            .cloned()
            .collect::<Vec<_>>();
        for app in apps {
            self.record_apps(&app);
        }
        self.state.leave_block(count);
    }

    fn statements(&mut self, statements: &'a [Stmt]) -> Option<Value<'a>> {
        self.constants(statements)?;
        let mut result = Vec::new();
        for statement in statements.iter().filter(|item| !is_test_statement(item)) {
            let is_conditional = is_conditional_statement(statement);
            if !is_conditional {
                result.clear();
            }
            let value = if is_conditional {
                let value = self.maybe(|evaluator| evaluator.statement(statement));
                if let Stmt::Local(local) = statement {
                    self.join_outer_meanings(&local.pat);
                }
                value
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

    fn join_outer_meanings(&mut self, pat: &Pat) {
        for identifier in identifiers_of(pat) {
            let name = identifier.to_string();
            let bindings = self.state.bindings().iter();
            if bindings.filter(|binding| binding.name == name).count() != 1 {
                continue;
            }
            let path = identifier.into();
            let outer = match self.sources.resolve(self.function, &path) {
                Ok(functions) => Value::Functions(functions),
                Err(Cause::CustomService)
                    if self.sources.constants_in(self.function, &path).is_empty() =>
                {
                    continue;
                }
                Err(cause) => Value::unknown(cause),
            };
            if let Some(variable) = self.state.get_mut(&name) {
                let value = std::mem::replace(variable, Value::Failure);
                *variable = outer.join(value);
            }
        }
    }

    fn constants(&mut self, statements: &'a [Stmt]) -> Option<()> {
        let mut constants: Vec<(String, Value<'a>)> = Vec::new();
        for statement in statements {
            let (name, value, attributes) = match statement {
                Stmt::Item(Item::Const(item)) => (&item.ident, &item.expr, &item.attrs),
                Stmt::Item(Item::Static(item)) => (&item.ident, &item.expr, &item.attrs),
                _ => continue,
            };
            let name = name.to_string();
            let mut value = self.evaluate(value)?;
            let known = constants.iter().position(|(known, _)| *known == name);
            match known.map(|place| constants.swap_remove(place)) {
                Some((_, known)) => value = known.join(value),
                None if is_conditional(attributes) => {
                    value = value.join(Value::unknown(Cause::Value));
                }
                None => {}
            }
            constants.push((name, value));
        }
        for (name, value) in constants {
            self.state.bind(name, value, false);
        }
        Some(())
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
            self.bind(&local.pat, value.clone(), &value);
            return Some(());
        };
        let value = self.matched(&init.expr, [&local.pat])?;
        if let Some((_, otherwise)) = &init.diverge {
            let start = self.state.clone();
            self.evaluate(otherwise);
            self.state = start;
        }
        if !binds_names(&local.pat) && plain_variable(&init.expr).is_none() {
            self.record_apps(&value);
        }
        let value = self.with_written_type(value, &local.pat);
        let part = self.unknown(Cause::Value, &init.expr);
        self.match_on(&init.expr, &local.pat, value, &part);
        Some(())
    }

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

    pub(super) fn break_out(&mut self, node: &'a ExprBreak) -> Option<Value<'a>> {
        let value = match &node.expr {
            Some(expr) => Some(self.evaluate(expr)?),
            None => None,
        };
        self.leave_to(node.label.as_ref(), value, false);
        None
    }

    pub(super) fn leave_to(
        &mut self,
        label: Option<&Lifetime>,
        value: Option<Value<'a>>,
        is_next_turn: bool,
    ) {
        let label = label.map(name_of);
        let frame = self.exits.frames.iter().rposition(|frame| match &label {
            Some(label) => frame.label.as_ref() == Some(label),
            None => frame.is_loop,
        });
        if let Some(frame) = frame {
            self.leave(frame, value, is_next_turn);
        }
    }

    fn leave(&mut self, frame: usize, value: Option<Value<'a>>, is_next_turn: bool) {
        self.exits.breaks.push(Break {
            frame,
            is_next_turn,
            value,
            state: self.state.clone(),
        });
    }

    pub(super) fn may_break(&mut self) {
        for frame in 0..self.exits.frames.len() {
            self.leave(frame, None, false);
            if self.exits.frames[frame].is_loop {
                self.leave(frame, None, true);
            }
        }
    }

    pub(super) fn if_expression(&mut self, node: &'a ExprIf) -> Option<Value<'a>> {
        let count = self.state.bindings().len();
        self.evaluate(&node.cond)?;
        let mut fork = self.fork();
        fork.run(self, |evaluator| {
            let value = evaluator.block(&node.then_branch);
            evaluator.leave_block(count);
            value
        });
        fork.run(self, |evaluator| {
            evaluator.leave_block(count);
            evaluator.optional(node.else_branch.as_ref().map(|(_, expr)| expr.as_ref()))
        });
        fork.finish(self)
    }

    pub(super) fn match_expression(&mut self, node: &'a ExprMatch) -> Option<Value<'a>> {
        let value = self.matched(&node.expr, production_arms(node).map(|arm| &arm.pat))?;
        let part = self.unknown(Cause::Value, &node.expr);
        let mut fork = self.fork();
        for arm in production_arms(node) {
            let count = fork.start.bindings().len();
            let mut passed_guard = None;
            fork.run(self, |evaluator| {
                evaluator.match_on(&node.expr, &arm.pat, value.clone(), &part);
                if let Some((_, guard)) = &arm.guard {
                    evaluator.evaluate(guard)?;
                    passed_guard = Some(evaluator.state.clone());
                }
                let value = evaluator.evaluate(&arm.body);
                evaluator.leave_block(count);
                value
            });
            if let Some(mut state) = passed_guard {
                state.leave_block(count);
                let start = std::mem::take(&mut fork.start);
                fork.start = State::join(vec![start, state]).unwrap_or_default();
            }
        }
        fork.finish(self)
    }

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

fn name_of(label: &Lifetime) -> String {
    label.ident.to_string()
}
