use syn::{Expr, ExprForLoop, ExprLoop, ExprWhile, Label};

use crate::routing::services::Cause;

use super::bindings::{join_configs, State};
use super::changes::Changes;
use super::evaluate::{Evaluator, Outcome};
use super::flow::Break;
use super::unmodelled::Gap;
use super::values::Value;

struct Turn<'a> {
    start: State<'a>,
    next: Vec<State<'a>>,
    exits: Vec<Break<'a>>,
}

impl<'a> Evaluator<'a> {
    pub(super) fn for_loop(&mut self, node: &'a ExprForLoop, expr: &'a Expr) -> Option<Value<'a>> {
        let values = self.evaluate(&node.expr)?;
        self.give_away(&values, Gap::at(Cause::Value, &node.expr));
        let item = self.unknown(Cause::Value, &node.expr);
        self.repeat(node.label.as_ref(), expr, |evaluator| {
            evaluator.match_on(&node.expr, &node.pat, item.clone(), &item);
            evaluator.block(&node.body)
        })
    }

    pub(super) fn while_loop(&mut self, node: &'a ExprWhile, expr: &'a Expr) -> Option<Value<'a>> {
        self.repeat(node.label.as_ref(), expr, |evaluator| {
            evaluator.evaluate(&node.cond)?;
            evaluator.leave_to(None, None, false);
            evaluator.block(&node.body)
        })
    }

    pub(super) fn endless_loop(&mut self, node: &'a ExprLoop, expr: &'a Expr) -> Option<Value<'a>> {
        self.repeat(node.label.as_ref(), expr, |evaluator| {
            evaluator.block(&node.body)
        })
    }

    fn repeat(
        &mut self,
        label: Option<&Label>,
        syntax: &'a Expr,
        run: impl Fn(&mut Self) -> Option<Value<'a>>,
    ) -> Option<Value<'a>> {
        let changes = Changes::in_turn(syntax);
        let count = self.state.bindings().len();
        let start = self.state.clone();
        let outcome = std::mem::take(&mut self.outcome);
        let exits = self.exits.count();

        let mut turn = self.turn(label, &run);
        let carried = changes.carried(&turn, &start);
        if !carried.is_empty() {
            self.outcome = Outcome::default();
            self.exits.truncate(exits);
            self.state = start;
            for name in &carried {
                self.may_change_variable(name, Gap::at(Cause::Value, syntax));
            }
            turn = self.turn(label, &run);
            for state in &mut turn.next {
                self.state = std::mem::take(state);
                for name in &carried {
                    if let Some(value) = self.state.get(name).cloned() {
                        self.give_away(&value, Gap::at(Cause::Value, syntax));
                    }
                }
                *state = std::mem::take(&mut self.state);
            }
        }
        let inside = std::mem::replace(&mut self.outcome, outcome);
        self.outcome.join(inside);

        let has_next = !turn.next.is_empty();
        let mut value: Option<Value<'a>> = None;
        let mut ends = vec![turn.start];
        ends.extend(turn.next);
        for exit in turn.exits {
            ends.push(exit.state);
            value = match (value, exit.value) {
                (Some(left), Some(right)) => Some(left.join(right)),
                (left, right) => left.or(right),
            };
        }
        for end in &mut ends {
            self.state = std::mem::take(end);
            self.leave_block(count);
            *end = std::mem::take(&mut self.state);
        }
        self.state = State::join(ends)?;
        if has_next {
            self.add_earlier_turns(exits);
        }
        Some(value.unwrap_or_else(|| Value::unknown(Cause::Value)))
    }

    fn turn(
        &mut self,
        label: Option<&Label>,
        run: &impl Fn(&mut Self) -> Option<Value<'a>>,
    ) -> Turn<'a> {
        let start = self.state.clone();
        self.enter_frame(label, true);
        let end = run(self).map(|_| std::mem::take(&mut self.state));
        let (next, exits): (Vec<_>, Vec<_>) = self
            .leave_frame()
            .into_iter()
            .partition(|exit| exit.is_next_turn);
        let next = next.into_iter().map(|exit| exit.state);
        Turn {
            start,
            next: end.into_iter().chain(next).collect(),
            exits,
        }
    }

    fn add_earlier_turns(&mut self, (returns, breaks): (usize, usize)) {
        for (_, configs) in &mut self.exits.returns[returns..] {
            let own = std::mem::take(configs);
            *configs = join_configs(own, self.state.configs.clone());
        }
        for exit in &mut self.exits.breaks[breaks..] {
            exit.state.join_shared(&self.state);
        }
    }
}

impl Changes {
    fn in_turn(syntax: &Expr) -> Self {
        match syntax {
            Expr::ForLoop(node) => Self::in_body(&node.pat, &node.body),
            syntax => Self::in_expression(syntax),
        }
    }

    fn carried(&self, turn: &Turn<'_>, start: &State<'_>) -> Vec<String> {
        if turn.next.is_empty() {
            return Vec::new();
        }
        let is_carried = |name: &&String| {
            let only_adds = match start.get(name) {
                None | Some(Value::Config(_)) => true,
                Some(Value::List(_)) => self.only_adds(name) && !self.extended.contains(*name),
                Some(value) => {
                    let is_same = |state: &State<'_>| {
                        let next = state.get(name).and_then(Value::id);
                        next.is_some() && next == value.id()
                    };
                    self.only_adds(name) && turn.next.iter().all(is_same)
                }
            };
            start.is_mutable(name) && !only_adds
        };
        self.names()
            .into_iter()
            .filter(is_carried)
            .cloned()
            .collect()
    }
}
