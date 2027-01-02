use std::collections::HashMap;
use std::rc::Rc;

use crate::routing::services::{Expression, Presence, RouteEntry, Service};

#[derive(Clone)]
pub(super) struct Ordered<T>(Vec<Entry<T>>);

struct Entry<T> {
    number: usize,
    presence: Presence,
    value: Rc<T>,
}

pub(super) trait Registered: Clone {
    fn make_conditional(&mut self);
}

impl Registered for Service<'_> {
    fn make_conditional(&mut self) {
        match self {
            Self::Scope(scope) => scope.presence = Presence::Conditional,
            Self::Files(files) => files.presence = Presence::Conditional,
            Self::Resource(resource) => resource.presence = Presence::Conditional,
            Self::Unresolved(_) => {}
        }
    }
}

impl Registered for RouteEntry<'_> {
    fn make_conditional(&mut self) {
        match self {
            Self::Route(route) => route.presence = Presence::Conditional,
            Self::Unresolved(_) => {}
        }
    }
}

impl Registered for Expression<'_> {
    fn make_conditional(&mut self) {
        self.presence = Presence::Conditional;
    }
}

impl<T> Clone for Entry<T> {
    fn clone(&self) -> Self {
        Self {
            value: Rc::clone(&self.value),
            ..*self
        }
    }
}

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Ordered<T> {
    pub(super) fn push(&mut self, number: usize, presence: Presence, value: T) {
        self.0.push(Entry {
            number,
            presence,
            value: Rc::new(value),
        });
    }

    pub(super) fn append(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (Presence, &T)> {
        let entries = self.0.iter();
        entries.map(|entry| (entry.presence, entry.value.as_ref()))
    }

    pub(super) fn make_conditional(&mut self) {
        for entry in &mut self.0 {
            entry.presence = Presence::Conditional;
        }
    }

    fn shared_with(&self, other: &Self) -> usize {
        self.0
            .iter()
            .zip(&other.0)
            .take_while(|(left, right)| left.number == right.number)
            .count()
    }

    pub(super) fn extends(&self, other: &Self) -> bool {
        let rest = &other.0[self.shared_with(other)..];
        let has = |number| self.0.iter().any(|entry| entry.number == number);
        rest.iter().all(|entry| has(entry.number))
    }

    pub(super) fn join(mut self, other: Self) -> Self {
        let shared = self.shared_with(&other);
        let mut right = other.0;
        for (left, right) in self.0.iter_mut().zip(&right[..shared]) {
            left.presence = left.presence.and(right.presence);
        }
        let right = right.split_off(shared);
        if right.is_empty() && self.0.len() == shared {
            return self;
        }
        let left = self.0.split_off(shared);
        let places: HashMap<usize, usize> = right
            .iter()
            .enumerate()
            .map(|(place, entry)| (entry.number, place))
            .collect();
        let only_right = |entry: &&Entry<T>| !left.iter().any(|left| left.number == entry.number);
        let conditional = |entry: &Entry<T>| Entry {
            presence: Presence::Conditional,
            ..entry.clone()
        };
        let mut next = 0;
        for entry in &left {
            let Some(&place) = places.get(&entry.number) else {
                self.0.push(conditional(entry));
                continue;
            };
            if place >= next {
                let before = right[next..place].iter().filter(only_right);
                self.0.extend(before.map(conditional));
                next = place + 1;
            }
            self.0.push(Entry {
                presence: entry.presence.and(right[place].presence),
                ..entry.clone()
            });
        }
        let after = right[next..].iter().filter(only_right);
        self.0.extend(after.map(conditional));
        self
    }

    pub(super) fn join_places(self, other: Self, join: impl Fn(T, T) -> T) -> Self
    where
        T: Clone,
    {
        let pairs = self.0.into_iter().zip(other.0);
        let joined = pairs.map(|(left, right)| Entry {
            number: left.number,
            presence: left.presence.and(right.presence),
            value: Rc::new(join(
                Rc::unwrap_or_clone(left.value),
                Rc::unwrap_or_clone(right.value),
            )),
        });
        Self(joined.collect())
    }

    pub(super) fn into_values(self) -> Vec<T>
    where
        T: Clone,
    {
        let entries = self.0.into_iter();
        entries
            .map(|entry| Rc::unwrap_or_clone(entry.value))
            .collect()
    }

    pub(super) fn into_entries(self) -> Vec<T>
    where
        T: Registered,
    {
        let entries = self.0.into_iter();
        entries
            .map(|entry| {
                let mut value = Rc::unwrap_or_clone(entry.value);
                if entry.presence == Presence::Conditional {
                    value.make_conditional();
                }
                value
            })
            .collect()
    }
}
