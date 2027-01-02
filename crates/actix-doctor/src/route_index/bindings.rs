//! The variables and `ServiceConfig` values of a running function, and how branches change them.

use syn::Pat;

use crate::routing::services::Cause;

use super::values::{Group, Value};

#[derive(Clone)]
pub(super) struct Binding<'a> {
    name: String,
    value: Value<'a>,
}

#[derive(Clone, Default)]
pub(super) struct State<'a> {
    bindings: Vec<Binding<'a>>,
    pub(super) configs: Vec<Group<'a>>,
}

impl<'a> State<'a> {
    pub(super) fn get(&self, name: &str) -> Option<&Value<'a>> {
        find(&self.bindings, name)
    }

    pub(super) fn bind(&mut self, name: String, value: Value<'a>) {
        self.bindings.push(Binding { name, value });
    }

    /// Gives a variable another value. Text and lists are then unknown, as for `let mut`.
    pub(super) fn assign(&mut self, name: &str, value: Value<'a>) {
        let value = if value.can_change_in_place() {
            Value::unknown(Cause::Value)
        } else {
            value
        };
        let binding = self
            .bindings
            .iter_mut()
            .rev()
            .find(|binding| binding.name == name);
        if let Some(binding) = binding {
            binding.value = value;
        }
    }

    /// Binds the names of a pattern. A name that takes only a part of a value gets `part`.
    ///
    /// So does a `mut` name for text or a list, because nothing follows calls like `push_str`.
    pub(super) fn bind_pattern(&mut self, pat: &Pat, value: Value<'a>, part: &Value<'a>) {
        match pat {
            Pat::Ident(pat) => {
                if let Some((_, pat)) = &pat.subpat {
                    self.bind_pattern(pat, part.clone(), part);
                }
                let value = if pat.mutability.is_some() && value.can_change_in_place() {
                    part.clone()
                } else {
                    value
                };
                self.bind(pat.ident.to_string(), value);
            }
            Pat::Type(pat) => self.bind_pattern(&pat.pat, value, part),
            Pat::Paren(pat) => self.bind_pattern(&pat.pat, value, part),
            Pat::Reference(pat) => self.bind_pattern(&pat.pat, value, part),
            Pat::TupleStruct(pat) if pat.elems.len() == 1 => {
                self.bind_pattern(&pat.elems[0], value, part);
            }
            Pat::Tuple(pat) => match value {
                Value::List(values) if values.len() == pat.elems.len() => {
                    for (pat, value) in pat.elems.iter().zip(values) {
                        self.bind_pattern(pat, value, part);
                    }
                }
                _ => self.bind_parts(&pat.elems, part),
            },
            Pat::TupleStruct(pat) => self.bind_parts(&pat.elems, part),
            Pat::Slice(pat) => self.bind_parts(&pat.elems, part),
            Pat::Struct(pat) => {
                self.bind_parts(pat.fields.iter().map(|field| field.pat.as_ref()), part);
            }
            Pat::Or(pat) => self.bind_parts(&pat.cases, part),
            _ => {}
        }
    }

    fn bind_parts<'p>(&mut self, pats: impl IntoIterator<Item = &'p Pat>, part: &Value<'a>) {
        for pat in pats {
            self.bind_pattern(pat, part.clone(), part);
        }
    }

    pub(super) fn bindings(&self) -> &[Binding<'a>] {
        &self.bindings
    }

    /// Starts a function with these variables and returns the ones of its caller.
    pub(super) fn enter(&mut self, bindings: Vec<Binding<'a>>) -> Vec<Binding<'a>> {
        std::mem::replace(&mut self.bindings, bindings)
    }

    /// Drops the variables that a block declared after the first `count`.
    pub(super) fn leave_block(&mut self, count: usize) {
        self.bindings.truncate(count);
    }

    /// The state after any of these branches, or `None` when no branch goes on.
    pub(super) fn join(states: Vec<Self>) -> Option<Self> {
        states.into_iter().reduce(Self::join_two)
    }

    fn join_two(self, other: Self) -> Self {
        let (longer, shorter) = if self.bindings.len() >= other.bindings.len() {
            (&self.bindings, &other.bindings)
        } else {
            (&other.bindings, &self.bindings)
        };
        let declared = longer[shorter.len()..]
            .iter()
            .map(|binding| Binding {
                name: binding.name.clone(),
                value: match find(shorter, &binding.name) {
                    Some(value) => value.clone().join(binding.value.clone()),
                    None => binding.value.clone(),
                },
            })
            .collect::<Vec<_>>();
        let mut bindings = self
            .bindings
            .into_iter()
            .zip(other.bindings)
            .map(|(left, right)| Binding {
                name: left.name,
                value: left.value.join(right.value),
            })
            .collect::<Vec<_>>();
        bindings.extend(declared);
        Self {
            bindings,
            configs: join_configs(self.configs, other.configs),
        }
    }
}

pub(super) fn join_configs<'a>(left: Vec<Group<'a>>, right: Vec<Group<'a>>) -> Vec<Group<'a>> {
    left.into_iter()
        .zip(right)
        .map(|(left, right)| left.join(right))
        .collect()
}

pub(super) fn values<'s, 'a>(bindings: &'s [Binding<'a>]) -> impl Iterator<Item = &'s Value<'a>> {
    bindings.iter().map(|binding| &binding.value)
}

fn find<'s, 'a>(bindings: &'s [Binding<'a>], name: &str) -> Option<&'s Value<'a>> {
    bindings
        .iter()
        .rev()
        .find(|binding| binding.name == name)
        .map(|binding| &binding.value)
}
