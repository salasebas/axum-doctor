use syn::{
    Block, Expr, ExprBreak, ExprForLoop, ExprIf, ExprLoop, ExprMatch, ExprWhile, Item, Label,
    Lifetime, Local, Stmt,
};
use web_doctor_core::rust_rules::is_conditional_statement;
use web_doctor_engine::functions::{is_test_statement, production_arms};

use crate::routing::services::Cause;

use super::bindings::{values, State};
use super::changes::Changes;
use super::evaluate::Evaluator;
use super::values::{Group, Value};

#[derive(Default)]
pub(super) struct Exits<'a> {
    pub(super) returns: Vec<(Value<'a>, Vec<Group<'a>>)>,
    frames: Vec<Frame>,
    breaks: Vec<Break<'a>>,
}

struct Frame {
    label: Option<String>,
    is_loop: bool,
}

struct Break<'a> {
    frame: usize,
    value: Option<Value<'a>>,
    state: State<'a>,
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
        self.exits.frames.push(Frame {
            label: Some(name_of(&label.name)),
            is_loop: false,
        });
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

    fn leave_frame(&mut self) -> Vec<Break<'a>> {
        self.exits.frames.pop();
        let frame = self.exits.frames.len();
        let breaks = std::mem::take(&mut self.exits.breaks);
        let (inner, outer) = breaks.into_iter().partition(|exit| exit.frame == frame);
        self.exits.breaks = outer;
        inner
    }

    fn leave_block(&mut self, count: usize) {
        let dropped = self.state.bindings().get(count..).unwrap_or_default();
        let apps = values(dropped)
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

    fn constants(&mut self, statements: &'a [Stmt]) -> Option<()> {
        let mut constants: Vec<(String, Value<'a>)> = Vec::new();
        for statement in statements {
            let (name, value) = match statement {
                Stmt::Item(Item::Const(item)) => (&item.ident, &item.expr),
                Stmt::Item(Item::Static(item)) => (&item.ident, &item.expr),
                _ => continue,
            };
            let name = name.to_string();
            let value = self.evaluate(value)?;
            match constants.iter_mut().find(|(known, _)| *known == name) {
                Some((_, known)) => {
                    let first = std::mem::replace(known, Value::Failure);
                    *known = first.join(value);
                }
                None => constants.push((name, value)),
            }
        }
        for (name, value) in constants {
            self.state.bind(name, value);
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
            self.state.bind_pattern(&local.pat, value.clone(), &value);
            return Some(());
        };
        let value = self.evaluate(&init.expr)?;
        if let Some((_, otherwise)) = &init.diverge {
            let start = self.state.clone();
            self.evaluate(otherwise);
            self.state = start;
        }
        self.record_apps(&value);
        let value = self.with_written_type(value, &local.pat);
        let part = self.unknown(Cause::Value, &init.expr);
        self.state.bind_pattern(&local.pat, value, &part);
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
        self.leave_to(node.label.as_ref(), value);
        None
    }

    pub(super) fn leave_to(&mut self, label: Option<&Lifetime>, value: Option<Value<'a>>) {
        let label = label.map(name_of);
        let frame = self.exits.frames.iter().rposition(|frame| match &label {
            Some(label) => frame.label.as_ref() == Some(label),
            None => frame.is_loop,
        });
        if let Some(frame) = frame {
            self.exits.breaks.push(Break {
                frame,
                value,
                state: self.state.clone(),
            });
        }
    }

    fn repeat(
        &mut self,
        label: Option<&Label>,
        syntax: &Expr,
        run: impl FnOnce(&mut Self) -> Option<Value<'a>>,
    ) -> Option<Value<'a>> {
        self.forget_what_a_loop_changes(&Changes::in_expression(syntax), syntax);
        let count = self.state.bindings().len();
        self.exits.frames.push(Frame {
            label: label.map(|label| name_of(&label.name)),
            is_loop: true,
        });
        let mut ends = vec![self.state.clone()];
        let end = run(self).map(|_| std::mem::take(&mut self.state));
        ends.extend(end);
        let mut value: Option<Value<'a>> = None;
        for exit in self.leave_frame() {
            ends.push(exit.state);
            value = match (value, exit.value) {
                (Some(left), Some(right)) => Some(left.join(right)),
                (left, right) => left.or(right),
            };
        }
        let mut left = Vec::new();
        for end in ends {
            self.state = end;
            self.leave_block(count);
            left.push(std::mem::take(&mut self.state));
        }
        self.state = State::join(left)?;
        Some(value.unwrap_or_else(|| Value::unknown(Cause::Value)))
    }

    pub(super) fn for_loop(&mut self, node: &'a ExprForLoop, expr: &Expr) -> Option<Value<'a>> {
        let values = self.evaluate(&node.expr)?;
        self.record_apps(&values);
        let item = self.unknown(Cause::Value, &node.expr);
        self.repeat(node.label.as_ref(), expr, |evaluator| {
            evaluator.state.bind_pattern(&node.pat, item.clone(), &item);
            evaluator.block(&node.body)
        })
    }

    pub(super) fn while_loop(&mut self, node: &'a ExprWhile, expr: &Expr) -> Option<Value<'a>> {
        let count = self.state.bindings().len();
        self.evaluate(&node.cond)?;
        let value = self.repeat(node.label.as_ref(), expr, |evaluator| {
            evaluator.block(&node.body)
        });
        self.leave_block(count);
        value
    }

    pub(super) fn endless_loop(&mut self, node: &'a ExprLoop, expr: &Expr) -> Option<Value<'a>> {
        self.repeat(node.label.as_ref(), expr, |evaluator| {
            evaluator.block(&node.body)
        })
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
        let value = self.evaluate(&node.expr)?;
        let part = self.unknown(Cause::Value, &node.expr);
        let mut fork = self.fork();
        for arm in production_arms(node) {
            let count = fork.start.bindings().len();
            let mut passed_guard = None;
            fork.run(self, |evaluator| {
                evaluator.state.bind_pattern(&arm.pat, value.clone(), &part);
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
