use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::LineColumn;
use web_doctor_core::SourceSpan;

use super::body::{Method, Policy};
use super::order::{add_placements, join_branch_placements, Order, Placement};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Route {
    pub(in crate::rules) label: String,
    pub(in crate::rules) path: Option<String>,
    pub(in crate::rules) span: SourceSpan,
    pub(super) factories: BTreeSet<usize>,
    pub(super) registration: (usize, LineColumn),
    pub(super) handler: Option<usize>,
    pub(in crate::rules) methods: Vec<Method>,
    pub(in crate::rules) placements: Vec<Placement>,
}

const MAX_NESTED_ROUTES: usize = 4_096;
const MAX_TUPLE_VALUES: usize = 64;

type Site = ((usize, LineColumn), usize, usize);

impl Route {
    fn site(&self) -> Site {
        (self.registration, self.span.line, self.span.column)
    }

    fn is_same_mount(&self, other: &Self) -> bool {
        let Self {
            label,
            path,
            span,
            registration,
            handler,
            factories: _,
            methods: _,
            placements: _,
        } = self;
        *registration == other.registration
            && *span == other.span
            && *label == other.label
            && *path == other.path
            && *handler == other.handler
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Service {
    pub(in crate::rules) package: String,
    pub(in crate::rules) span: SourceSpan,
    pub(in crate::rules) routes: Vec<Route>,
    pub(super) handed_over: bool,
    pub(in crate::rules) all_routes_known: bool,
    pub(super) rewritten_uri_matters: bool,
    pub(super) method_fallback: Option<SourceSpan>,
}

impl Service {
    /// Adds the routes of a nested or merged router, or marks them as unknown when a router that
    /// contains itself several times over grows past the limit.
    pub(super) fn add_child(&mut self, child: Self) {
        self.rewritten_uri_matters |= child.rewritten_uri_matters;
        if self.routes.len() + child.routes.len() > MAX_NESTED_ROUTES {
            self.all_routes_known = false;
            return;
        }
        self.all_routes_known &= child.all_routes_known;
        join_routes(&mut self.routes, child.routes, Join::Exposures);
    }

    pub(super) fn apply_layer(&mut self, layer: &Layer, span: &SourceSpan) {
        if layer.order.normalizes_path() && !self.rewritten_uri_matters {
            for placement in placements(&mut self.routes) {
                placement.normalize_late(span);
            }
        }
        cover_routes(&mut self.routes, layer);
    }

    pub(super) fn apply_method_fallback(&mut self, span: SourceSpan) {
        set_method_fallback(&mut self.routes);
        self.method_fallback = Some(span);
    }

    pub(super) fn mark_late_route(&self, route: &mut Route) {
        let Some(span) = &self.method_fallback else {
            return;
        };
        let may_extend_earlier_route = self.routes.iter().any(|earlier| {
            (earlier.path.is_none() || route.path.is_none() || earlier.path == route.path)
                && earlier
                    .placements
                    .iter()
                    .any(Placement::has_method_fallback)
        });
        if !may_extend_earlier_route {
            for placement in &mut route.placements {
                placement.add_after_method_fallback(span);
            }
        }
    }
}

fn placements(routes: &mut [Route]) -> impl Iterator<Item = &mut Placement> {
    routes.iter_mut().flat_map(|route| &mut route.placements)
}

pub(super) fn set_method_fallback(routes: &mut [Route]) {
    for placement in placements(routes) {
        placement.set_method_fallback();
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Layer {
    pub(super) body: Policy,
    pub(super) order: Order,
}

impl Layer {
    pub(super) fn outside(self, inner: Self) -> Self {
        Self {
            body: self.body.outside(inner.body),
            order: self.order.outside(inner.order),
        }
    }

    fn join(self, other: Self) -> Self {
        Self {
            body: self.body.join(other.body),
            order: self.order.join(other.order),
        }
    }
}

pub(super) fn cover_routes(routes: &mut [Route], layer: &Layer) {
    for route in routes {
        for method in &mut route.methods {
            method.policy = layer.body.outside(method.policy);
        }
        for placement in &mut route.placements {
            placement.wrap(&layer.order);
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
                    join_branch_methods(&mut known.methods, route.methods);
                    join_branch_placements(&mut known.placements, route.placements);
                }
                Join::Exposures => {
                    add_placements(&mut known.placements, route.placements);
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
    UnixListener,
    /// `runs` starts once something polls the future, which then returns `output`.
    Future {
        runs: BTreeSet<Task>,
        output: Box<Value>,
    },
    Tuple(Vec<Value>),
}

/// Work that starts once something polls its future.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Task {
    Call { caller: usize, callee: usize },
    Serve(usize),
}

impl Value {
    /// Builds a tuple, or keeps only its services when it holds too many values to track.
    pub(super) fn tuple(values: Vec<Self>) -> Self {
        if values.iter().map(Self::size).sum::<usize>() > MAX_TUPLE_VALUES {
            return handed_over(values);
        }
        Self::Tuple(values)
    }

    fn size(&self) -> usize {
        match self {
            Self::Tuple(values) => values.iter().map(Self::size).sum::<usize>().max(1),
            Self::Future { output, .. } if **output != Self::Opaque => 1 + output.size(),
            _ => 1,
        }
    }

    /// Builds a future of an unknown value, and forgets an output too large to track.
    pub(super) fn future(runs: BTreeSet<Task>, output: Self) -> Self {
        if runs.is_empty() && !output.holds_future() {
            return output;
        }
        let output = if output.size() > MAX_TUPLE_VALUES {
            Self::Opaque
        } else {
            output
        };
        Self::Future {
            runs,
            output: Box::new(output),
        }
    }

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
                left.all_routes_known &= right.all_routes_known;
                left.rewritten_uri_matters |= right.rewritten_uri_matters;
                left.method_fallback = left.method_fallback.or(right.method_fallback);
                join_routes(&mut left.routes, right.routes, Join::Branches);
                Self::Service(left)
            }
            (Self::MethodRouter(mut left), Self::MethodRouter(right)) => {
                join_routes(&mut left, right, Join::Branches);
                Self::MethodRouter(left)
            }
            (
                Self::Future { mut runs, output },
                Self::Future {
                    runs: other_runs,
                    output: other,
                },
            ) => {
                runs.extend(other_runs);
                Self::future(runs, output.join(*other))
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

    pub(super) fn unresolved(mut self) -> Self {
        let layer = Layer {
            body: Policy::UNKNOWN,
            order: Order::default(),
        };
        match &mut self {
            Self::Service(service) => {
                service.all_routes_known = false;
                cover_routes(&mut service.routes, &layer);
            }
            Self::MethodRouter(methods) => cover_routes(methods, &layer),
            Self::Tuple(values) => {
                for value in values {
                    *value = std::mem::replace(value, Self::Opaque).unresolved();
                }
            }
            Self::Opaque
            | Self::Moved
            | Self::Builder(_)
            | Self::Component(_)
            | Self::UnixListener
            | Self::Future { .. } => {}
        }
        self
    }

    pub(super) fn holds_service(&self) -> bool {
        match self {
            Self::Service(_) | Self::MethodRouter(_) => true,
            Self::Tuple(values) => values.iter().any(Self::holds_service),
            Self::Opaque
            | Self::Moved
            | Self::Builder(_)
            | Self::Component(_)
            | Self::UnixListener
            | Self::Future { .. } => false,
        }
    }

    pub(super) fn holds_future(&self) -> bool {
        match self {
            Self::Future { .. } => true,
            Self::Tuple(values) => values.iter().any(Self::holds_future),
            _ => false,
        }
    }

    /// Joins the futures that code may poll once it receives this value.
    pub(super) fn futures(&self) -> Self {
        match self {
            Self::Future { .. } => self.clone(),
            Self::Tuple(values) => values
                .iter()
                .map(Self::futures)
                .fold(Self::Opaque, Self::join),
            _ => Self::Opaque,
        }
    }

    pub(super) fn is_unknown(&self) -> bool {
        match self {
            Self::Opaque | Self::Future { .. } => true,
            Self::Tuple(values) => values.iter().all(Self::is_unknown),
            _ => false,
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

    pub(super) fn order(&self) -> Order {
        match self {
            Self::Builder(layer) | Self::Component(layer) => layer.order.clone(),
            Self::Tuple(values) => values
                .iter()
                .map(Self::order)
                .fold(Order::default(), Order::outside),
            _ => Order::default(),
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

pub(super) fn handed_over(args: Vec<Value>) -> Value {
    let futures = args
        .iter()
        .map(Value::futures)
        .fold(Value::Opaque, Value::join);
    let mut value = args
        .into_iter()
        .filter(Value::holds_service)
        .fold(Value::Opaque, Value::join)
        .unresolved();
    if let Value::Service(service) = &mut value {
        service.handed_over = true;
    }
    if value == Value::Opaque {
        return futures;
    }
    value
}
