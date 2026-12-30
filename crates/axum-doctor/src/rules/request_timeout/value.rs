use std::collections::BTreeSet;

use crate::model::SourceSpan;

use super::wait::Wait;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::rules) enum Coverage {
    Missing,
    Unresolved(String),
    Covered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Route {
    pub(in crate::rules) label: String,
    pub(in crate::rules) span: SourceSpan,
    pub(super) factories: BTreeSet<usize>,
    pub(super) registration: (usize, proc_macro2::LineColumn),
    pub(in crate::rules) wait: Wait,
    pub(in crate::rules) coverage: Coverage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Service {
    pub(in crate::rules) package: String,
    pub(in crate::rules) span: SourceSpan,
    pub(in crate::rules) routes: Vec<Route>,
    pub(super) handed_over: bool,
}

pub(super) fn cover_routes(routes: &mut [Route], layer: &Coverage) {
    for route in routes {
        if route.coverage < *layer {
            route.coverage = layer.clone();
        }
    }
}

pub(super) fn join_routes(
    routes: &mut Vec<Route>,
    other: Vec<Route>,
    pick: fn(Coverage, Coverage) -> Coverage,
) {
    for route in other {
        let known = routes.iter_mut().find(|known| {
            known.span == route.span
                && known.label == route.label
                && known.registration == route.registration
                && known.wait == route.wait
        });
        if let Some(known) = known {
            known.factories.extend(route.factories);
            known.coverage = pick(known.coverage.clone(), route.coverage);
        } else {
            routes.push(route);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Value {
    Opaque,
    Moved,
    Service(Service),
    MethodRouter(Vec<Route>),
    Builder(Coverage),
    Component(Coverage),
    Tuple(Vec<Value>),
}

impl Value {
    pub(super) fn returned_by(&mut self, id: usize) {
        match self {
            Self::Service(service) => {
                for route in &mut service.routes {
                    route.factories.insert(id);
                }
            }
            Self::Tuple(values) => {
                for value in values {
                    value.returned_by(id);
                }
            }
            _ => {}
        }
    }

    pub(super) fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Moved, _) | (_, Self::Moved) => Self::Moved,
            (Self::Service(mut left), Self::Service(right)) => {
                left.handed_over |= right.handed_over;
                join_routes(&mut left.routes, right.routes, Coverage::max);
                Self::Service(left)
            }
            (Self::MethodRouter(mut left), Self::MethodRouter(right)) => {
                join_routes(&mut left, right, Coverage::max);
                Self::MethodRouter(left)
            }
            (service @ Self::Service(_), _) | (_, service @ Self::Service(_)) => service,
            (Self::Builder(left), Self::Builder(right)) => Self::Builder(left.max(right)),
            (Self::Component(left), Self::Component(right)) => Self::Component(left.max(right)),
            (Self::Tuple(left), Self::Tuple(right)) if left.len() == right.len() => Self::Tuple(
                left.into_iter()
                    .zip(right)
                    .map(|(left, right)| left.join(right))
                    .collect(),
            ),
            (Self::Opaque, value) | (value, _) => value,
        }
    }

    pub(super) fn unresolved(mut self, reason: &str) -> Self {
        let coverage = Coverage::Unresolved(reason.to_owned());
        match &mut self {
            Self::Service(service) => cover_routes(&mut service.routes, &coverage),
            Self::MethodRouter(methods) => cover_routes(methods, &coverage),
            Self::Tuple(values) => {
                for value in values {
                    *value = std::mem::replace(value, Self::Opaque).unresolved(reason);
                }
            }
            Self::Opaque | Self::Moved | Self::Builder(_) | Self::Component(_) => {}
        }
        self
    }

    pub(super) fn holds_service(&self) -> bool {
        match self {
            Self::Service(_) | Self::MethodRouter(_) => true,
            Self::Tuple(values) => values.iter().any(Self::holds_service),
            Self::Opaque | Self::Moved | Self::Builder(_) | Self::Component(_) => false,
        }
    }

    pub(super) fn coverage(&self) -> Option<Coverage> {
        match self {
            Self::Builder(coverage) | Self::Component(coverage) => Some(coverage.clone()),
            Self::Tuple(values) => values
                .iter()
                .map(Self::coverage)
                .try_fold(Coverage::Missing, |left, right| Some(left.max(right?))),
            Self::Opaque | Self::Moved | Self::Service(_) | Self::MethodRouter(_) => None,
        }
    }
}

pub(super) fn wrap(inner: Value, layer: &Coverage) -> Value {
    match inner {
        Value::Service(mut service) => {
            cover_routes(&mut service.routes, layer);
            Value::Service(service)
        }
        Value::MethodRouter(mut methods) => {
            cover_routes(&mut methods, layer);
            Value::MethodRouter(methods)
        }
        _ => Value::Component(layer.clone()),
    }
}

pub(super) fn handed_over(args: Vec<Value>, callee: &str) -> Value {
    let mut value = args
        .into_iter()
        .filter(Value::holds_service)
        .fold(Value::Opaque, Value::join)
        .unresolved(callee);
    if let Value::Service(service) = &mut value {
        service.handed_over = true;
    }
    value
}
