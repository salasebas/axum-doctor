use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::LineColumn;

use super::body::{Method, Policy};
use crate::model::SourceSpan;

use super::wait::Wait;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct HandlerUse {
    pub(super) caller: usize,
    pub(super) position: LineColumn,
    pub(super) handler: usize,
}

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
    pub(super) registration: (usize, LineColumn),
    pub(super) handler: Option<HandlerUse>,
    pub(in crate::rules) wait: Option<Wait>,
    pub(in crate::rules) coverage: Coverage,
    pub(in crate::rules) methods: Vec<Method>,
}

type Site = ((usize, LineColumn), usize, usize);

impl Route {
    fn site(&self) -> Site {
        (self.registration, self.span.line, self.span.column)
    }

    fn is_same_mount(&self, other: &Self) -> bool {
        let Self {
            label,
            span,
            registration,
            handler,
            wait,
            factories: _,
            coverage: _,
            methods: _,
        } = self;
        *registration == other.registration
            && *span == other.span
            && *label == other.label
            && *handler == other.handler
            && *wait == other.wait
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Service {
    pub(in crate::rules) package: String,
    pub(in crate::rules) span: SourceSpan,
    pub(in crate::rules) routes: Vec<Route>,
    pub(super) handed_over: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Layer {
    pub(super) timeout: Coverage,
    pub(super) body: Policy,
}

impl Layer {
    pub(super) fn timeout(timeout: Coverage) -> Self {
        Self {
            timeout,
            body: Policy::INHERITED,
        }
    }

    pub(super) fn outside(self, inner: Self) -> Self {
        Self {
            timeout: self.timeout.max(inner.timeout),
            body: self.body.outside(inner.body),
        }
    }

    fn join(self, other: Self) -> Self {
        Self {
            timeout: self.timeout.max(other.timeout),
            body: self.body.join(other.body),
        }
    }
}

pub(super) fn cover_routes(routes: &mut [Route], layer: &Layer) {
    for route in routes {
        if route.coverage < layer.timeout {
            route.coverage = layer.timeout.clone();
        }
        for method in &mut route.methods {
            method.policy = layer.body.outside(method.policy);
        }
    }
}

pub(super) enum Join {
    Branches,
    Exposures,
}

pub(super) fn join_routes(routes: &mut Vec<Route>, other: Vec<Route>, join: Join) {
    let mut positions_by_site = other
        .iter()
        .map(|route| (route.site(), Vec::new()))
        .collect::<BTreeMap<_, _>>();
    for (position, route) in routes.iter().enumerate() {
        if let Some(positions) = positions_by_site.get_mut(&route.site()) {
            positions.push(position);
        }
    }
    for route in other {
        let positions = positions_by_site.entry(route.site()).or_default();
        let known = positions
            .iter()
            .copied()
            .find(|&position| routes[position].is_same_mount(&route));
        if let Some(position) = known {
            let known = &mut routes[position];
            known.factories.extend(route.factories);
            match join {
                Join::Branches => {
                    known.coverage = known.coverage.clone().max(route.coverage);
                    join_branch_methods(&mut known.methods, route.methods);
                }
                Join::Exposures => {
                    known.coverage = known.coverage.clone().min(route.coverage);
                    for method in route.methods {
                        if !known.methods.contains(&method) {
                            known.methods.push(method);
                        }
                    }
                }
            }
        } else {
            positions.push(routes.len());
            routes.push(route);
        }
    }
}

fn join_branch_methods(methods: &mut Vec<Method>, mut incoming: Vec<Method>) {
    let mut unmatched = Vec::new();
    for existing in methods.iter_mut() {
        if let Some(i) = incoming.iter().position(|m| m == existing) {
            incoming.remove(i);
        } else {
            unmatched.push(existing);
        }
    }
    for existing in unmatched {
        if let Some(i) = incoming.iter().position(|m| m.name == existing.name) {
            existing.join(incoming.remove(i));
        }
    }
    methods.extend(incoming);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Value {
    Opaque,
    Moved,
    Service(Service),
    MethodRouter(Vec<Route>),
    Builder(Layer),
    Component(Layer),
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
                join_routes(&mut left.routes, right.routes, Join::Branches);
                Self::Service(left)
            }
            (Self::MethodRouter(mut left), Self::MethodRouter(right)) => {
                join_routes(&mut left, right, Join::Branches);
                Self::MethodRouter(left)
            }
            (service @ Self::Service(_), _) | (_, service @ Self::Service(_)) => service,
            (Self::Builder(left), Self::Builder(right)) => Self::Builder(left.join(right)),
            (Self::Component(left), Self::Component(right)) => Self::Component(left.join(right)),
            (Self::Opaque, mut value) | (mut value, Self::Opaque) => {
                if let Self::Component(layer) | Self::Builder(layer) = &mut value {
                    layer.body = Policy::UNKNOWN;
                }
                value
            }
            (Self::Tuple(left), Self::Tuple(right)) if left.len() == right.len() => Self::Tuple(
                left.into_iter()
                    .zip(right)
                    .map(|(left, right)| left.join(right))
                    .collect(),
            ),
            (value, _) => value,
        }
    }

    pub(super) fn unresolved(mut self, reason: &str) -> Self {
        let layer = Layer {
            timeout: Coverage::Unresolved(reason.to_owned()),
            body: Policy::UNKNOWN,
        };
        match &mut self {
            Self::Service(service) => cover_routes(&mut service.routes, &layer),
            Self::MethodRouter(methods) => cover_routes(methods, &layer),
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

    pub(super) fn body_policy(&self) -> Policy {
        match self {
            Self::Builder(layer) | Self::Component(layer) => layer.body,
            Self::MethodRouter(routes) => routes
                .iter()
                .flat_map(|route| &route.methods)
                .map(|method| method.policy)
                .reduce(Policy::join)
                .unwrap_or(Policy::UNKNOWN),
            Self::Tuple(values) => values
                .iter()
                .map(Self::body_policy)
                .fold(Policy::INHERITED, Policy::outside),
            _ => Policy::UNKNOWN,
        }
    }

    pub(super) fn coverage(&self) -> Option<Coverage> {
        match self {
            Self::Builder(layer) | Self::Component(layer) => Some(layer.timeout.clone()),
            Self::Tuple(values) => values
                .iter()
                .map(Self::coverage)
                .try_fold(Coverage::Missing, |left, right| Some(left.max(right?))),
            Self::Opaque | Self::Moved | Self::Service(_) | Self::MethodRouter(_) => None,
        }
    }
}

pub(super) fn wrap(inner: Value, layer: &Layer) -> Value {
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
