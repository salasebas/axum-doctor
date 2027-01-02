use crate::routing::services::Cause;

use super::values::{Group, Value};

#[derive(Clone)]
pub(super) struct Binding<'a> {
    pub(super) name: String,
    pub(super) value: Value<'a>,
    is_mutable: bool,
}

#[derive(Clone, Default)]
pub(super) struct State<'a> {
    bindings: Vec<Binding<'a>>,
    pub(super) configs: Vec<Group<'a>>,
}

impl<'a> State<'a> {
    pub(super) fn get(&self, name: &str) -> Option<&Value<'a>> {
        find(&self.bindings, name).map(|binding| &binding.value)
    }

    pub(super) fn is_mutable(&self, name: &str) -> bool {
        find(&self.bindings, name).is_some_and(|binding| binding.is_mutable)
    }

    pub(super) fn bind(&mut self, name: String, value: Value<'a>, is_mutable: bool) {
        self.bindings.push(Binding {
            name,
            value,
            is_mutable,
        });
    }

    pub(super) fn assign(&mut self, name: &str, value: Value<'a>) {
        let value = if value.is_text() {
            Value::unknown(Cause::Value)
        } else {
            value
        };
        if let Some(variable) = self.get_mut(name) {
            *variable = value;
        }
    }

    pub(super) fn get_mut(&mut self, name: &str) -> Option<&mut Value<'a>> {
        let mut bindings = self.bindings.iter_mut().rev();
        bindings
            .find(|binding| binding.name == name)
            .map(|binding| &mut binding.value)
    }

    pub(super) fn move_out(&mut self, name: &str) -> Option<Value<'a>> {
        let variable = self.get_mut(name)?;
        Some(std::mem::replace(variable, Value::unknown(Cause::Value)))
    }

    pub(super) fn bindings(&self) -> &[Binding<'a>] {
        &self.bindings
    }

    pub(super) fn enter(&mut self, bindings: Vec<Binding<'a>>) -> Vec<Binding<'a>> {
        std::mem::replace(&mut self.bindings, bindings)
    }

    pub(super) fn leave_block(&mut self, count: usize) {
        self.bindings.truncate(count);
    }

    pub(super) fn join(states: Vec<Self>) -> Option<Self> {
        states.into_iter().reduce(Self::join_two)
    }

    fn join_two(self, other: Self) -> Self {
        let (mut longer, mut shorter) = (self.bindings, other.bindings);
        let is_swapped = longer.len() < shorter.len();
        if is_swapped {
            std::mem::swap(&mut longer, &mut shorter);
        }
        let mut declared = longer.split_off(shorter.len());
        for binding in &mut declared {
            let outer = shorter.iter_mut().rev();
            let mut outer = outer.filter(|outer| outer.name == binding.name);
            if let Some(outer) = outer.next() {
                let value = if outer.value.holds_app() {
                    std::mem::replace(&mut outer.value, Value::unknown(Cause::Value))
                } else {
                    outer.value.clone()
                };
                let own = std::mem::replace(&mut binding.value, Value::Failure);
                binding.value = value.join(own);
            }
        }
        if is_swapped {
            std::mem::swap(&mut longer, &mut shorter);
        }
        let shared = longer.into_iter().zip(shorter);
        let shared = shared.map(|(left, right)| left.join(right));
        Self {
            bindings: shared.chain(declared).collect(),
            configs: join_configs(self.configs, other.configs),
        }
    }

    pub(super) fn join_shared(&mut self, other: &Self) {
        for (variable, other) in self.bindings.iter_mut().zip(&other.bindings) {
            *variable = variable.clone().join(other.clone());
        }
        self.configs = join_configs(std::mem::take(&mut self.configs), other.configs.clone());
    }
}

impl Binding<'_> {
    fn join(self, other: Self) -> Self {
        Self {
            value: self.value.join(other.value),
            ..self
        }
    }
}

pub(super) fn join_configs<'a>(left: Vec<Group<'a>>, right: Vec<Group<'a>>) -> Vec<Group<'a>> {
    left.into_iter()
        .zip(right)
        .map(|(left, right)| left.join(right))
        .collect()
}

fn find<'s, 'a>(bindings: &'s [Binding<'a>], name: &str) -> Option<&'s Binding<'a>> {
    bindings.iter().rev().find(|binding| binding.name == name)
}
