//! What an expression can be while a function runs, and how two branches meet.

use std::rc::Rc;

use syn::ExprClosure;
use web_doctor_core::SourceSpan;

use crate::routing::guards::Guards;
use crate::routing::services::{
    Answer, App, Cause, DefaultService, Expression, Fallback, Presence, Resolved, Resource, Route,
    RouteEntry, Scope, Service, Setup,
};

use super::bindings::Binding;
use super::calls::Receiver;

const MAX_ALTERNATIVES: usize = 16;

#[derive(Clone)]
pub(super) enum Value<'a> {
    Unknown(Unknown<'a>),
    Text(Rc<str>),
    Guard(Guards),
    /// More than one when `cfg` selects between functions with the same name.
    Functions(Vec<usize>),
    Closure(Closure<'a>),
    /// Position of a `&mut ServiceConfig` in the state.
    Config(usize),
    App(Group<'a>),
    Scope(Group<'a>),
    Resource(Endpoint<'a>),
    Route(Rc<Route<'a>>),
    Service(Rc<Service<'a>>),
    /// The documents of a `SwaggerUi`, then its page.
    SwaggerUi(Vec<Service<'a>>),
    List(Vec<Value<'a>>),
    /// One of these, depending on a branch.
    OneOf(Vec<Value<'a>>),
}

#[derive(Clone, Copy)]
pub(super) struct Unknown<'a> {
    pub(super) cause: Cause,
    /// The expression that made the value.
    pub(super) origin: Option<Expression<'a>>,
}

#[derive(Clone)]
pub(super) struct Closure<'a> {
    pub(super) syntax: &'a ExprClosure,
    pub(super) function: usize,
    pub(super) captured: Rc<[Binding<'a>]>,
}

/// An `App`, a `Scope` or a `ServiceConfig` under construction.
#[derive(Clone)]
pub(super) struct Group<'a> {
    /// Copies of one value in several branches share this.
    pub(super) id: usize,
    pub(super) function: usize,
    pub(super) span: SourceSpan,
    pub(super) path: Resolved<String>,
    pub(super) path_span: SourceSpan,
    pub(super) guards: Guards,
    pub(super) services: Ordered<Service<'a>>,
    pub(super) setup: Arguments<'a>,
    pub(super) default_service: Option<DefaultService>,
}

/// A `Resource` under construction.
#[derive(Clone)]
pub(super) struct Endpoint<'a> {
    pub(super) id: usize,
    pub(super) span: SourceSpan,
    pub(super) paths: Resolved<Vec<String>>,
    pub(super) path_span: SourceSpan,
    pub(super) guards: Guards,
    pub(super) routes: Ordered<RouteEntry<'a>>,
    pub(super) setup: Arguments<'a>,
    pub(super) default_service: Option<DefaultService>,
}

#[derive(Clone, Default)]
pub(super) struct Arguments<'a> {
    pub(super) app_data: Ordered<Expression<'a>>,
    pub(super) layers: Ordered<Expression<'a>>,
}

/// Entries in the order of their registration. The number of an entry identifies the call that
/// added it, so two branches can tell which entries they share.
#[derive(Clone)]
pub(super) struct Ordered<T>(Vec<(usize, Rc<T>)>);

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

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Registered> Ordered<T> {
    pub(super) fn push(&mut self, number: usize, entry: T) {
        self.0.push((number, Rc::new(entry)));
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

    /// Keeps the entries that both branches share and makes the others conditional.
    fn join(mut self, mut other: Self) -> Self {
        let shared = self
            .0
            .iter()
            .zip(&other.0)
            .take_while(|(left, right)| left.0 == right.0)
            .count();
        let added = other.0.split_off(shared);
        self.0.extend(added);
        for (_, entry) in &mut self.0[shared..] {
            Rc::make_mut(entry).make_conditional();
        }
        self
    }

    pub(super) fn into_entries(self) -> Vec<T> {
        self.0
            .into_iter()
            .map(|(_, entry)| Rc::unwrap_or_clone(entry))
            .collect()
    }
}

impl<'a> Arguments<'a> {
    fn join(self, other: Self) -> Self {
        Self {
            app_data: self.app_data.join(other.app_data),
            layers: self.layers.join(other.layers),
        }
    }

    pub(super) fn finish(self) -> Setup<'a> {
        Setup {
            app_data: self.app_data.into_entries(),
            layers: self.layers.into_entries(),
        }
    }
}

impl<'a> Group<'a> {
    pub(super) fn new(
        id: usize,
        function: usize,
        span: SourceSpan,
        path: Resolved<String>,
        path_span: SourceSpan,
    ) -> Self {
        Self {
            id,
            function,
            span,
            path,
            path_span,
            guards: Guards::none(),
            services: Ordered::default(),
            setup: Arguments::default(),
            default_service: None,
        }
    }

    /// Adds what a function registered on an empty `ServiceConfig`.
    pub(super) fn absorb(&mut self, config: Self) {
        self.services.append(config.services);
        self.setup.app_data.append(config.setup.app_data);
        if config.default_service.is_some() {
            self.default_service = config.default_service;
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.services.is_empty() && self.setup.app_data.is_empty() && self.default_service.is_none()
    }

    pub(super) fn join(self, other: Self) -> Self {
        Self {
            guards: join_guards(&self.guards, &other.guards),
            services: self.services.join(other.services),
            setup: self.setup.join(other.setup),
            default_service: join_default(self.default_service, other.default_service),
            ..self
        }
    }

    pub(super) fn into_app(self) -> App<'a> {
        App {
            function: self.function,
            span: self.span,
            setup: self.setup.finish(),
            services: self.services.into_entries(),
            default_service: self.default_service,
        }
    }

    pub(super) fn into_scope(self) -> Scope<'a> {
        Scope {
            path_span: self.path_span,
            guards: self.guards,
            setup: self.setup.finish(),
            services: self.services.into_entries(),
            default_service: self.default_service,
            ..Scope::new(self.span, self.path)
        }
    }
}

impl<'a> Endpoint<'a> {
    fn join(self, other: Self) -> Self {
        Self {
            guards: join_guards(&self.guards, &other.guards),
            routes: self.routes.join(other.routes),
            setup: self.setup.join(other.setup),
            default_service: join_default(self.default_service, other.default_service),
            ..self
        }
    }

    pub(super) fn into_resource(self) -> Resource<'a> {
        Resource {
            path_span: self.path_span,
            guards: self.guards,
            setup: self.setup.finish(),
            answer: Answer::Routes {
                routes: self.routes.into_entries(),
                fallback: self
                    .default_service
                    .map_or(Fallback::MethodNotAllowed, Fallback::Custom),
            },
            ..Resource::new(self.span, self.paths)
        }
    }
}

fn join_guards(left: &Guards, right: &Guards) -> Guards {
    if left == right {
        left.clone()
    } else {
        Guards::custom()
    }
}

fn join_default(
    left: Option<DefaultService>,
    right: Option<DefaultService>,
) -> Option<DefaultService> {
    if left == right {
        return left;
    }
    right.or(left).map(|default| DefaultService {
        presence: Presence::Conditional,
        ..default
    })
}

impl<'a> Value<'a> {
    pub(super) fn unknown(cause: Cause) -> Self {
        Self::Unknown(Unknown {
            cause,
            origin: None,
        })
    }

    pub(super) fn receiver(&self) -> Option<Receiver> {
        Some(match self {
            Self::App(_) => Receiver::App,
            Self::Scope(_) => Receiver::Scope,
            Self::Config(_) => Receiver::Config,
            Self::Resource(_) => Receiver::Resource,
            Self::Route(_) => Receiver::Route,
            Self::Service(service) => match service.as_ref() {
                Service::Files(_) => Receiver::Files,
                _ => Receiver::Service,
            },
            Self::SwaggerUi(_) => Receiver::SwaggerUi,
            Self::Guard(_) => Receiver::Guard,
            Self::Unknown(_)
            | Self::Text(_)
            | Self::Functions(_)
            | Self::Closure(_)
            | Self::List(_)
            | Self::OneOf(_) => return None,
        })
    }

    /// Whether a function that receives this value can register something with it.
    pub(super) fn is_builder(&self) -> bool {
        match self {
            Self::List(values) | Self::OneOf(values) => values.iter().any(Self::is_builder),
            value => value.receiver().is_some(),
        }
    }

    /// Whether a method can change the value without an assignment, and without being noticed.
    pub(super) fn can_change_in_place(&self) -> bool {
        match self {
            Self::Text(_) => true,
            Self::List(_) => !self.holds_app(),
            Self::OneOf(values) => values.iter().any(Self::can_change_in_place),
            _ => false,
        }
    }

    pub(super) fn holds_app(&self) -> bool {
        match self {
            Self::App(_) => true,
            Self::List(values) | Self::OneOf(values) => values.iter().any(Self::holds_app),
            _ => false,
        }
    }

    pub(super) fn one_of(values: Vec<Self>) -> Self {
        let mut alternatives: Vec<Self> = Vec::new();
        for value in values {
            let found = match value {
                Self::OneOf(values) => values,
                value => vec![value],
            };
            for value in found {
                if !alternatives.iter().any(|other| other.is_same(&value)) {
                    alternatives.push(value);
                }
            }
        }
        if alternatives.len() > MAX_ALTERNATIVES {
            return Self::unknown(Cause::TooLarge);
        }
        match alternatives.pop() {
            Some(only) if alternatives.is_empty() => only,
            Some(last) => {
                alternatives.push(last);
                Self::OneOf(alternatives)
            }
            None => Self::unknown(Cause::Value),
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unknown(left), Self::Unknown(right)) => {
                left.cause == right.cause && has_same_origin(left, right)
            }
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::Guard(left), Self::Guard(right)) => left == right,
            (Self::Functions(left), Self::Functions(right)) => left == right,
            (Self::Closure(left), Self::Closure(right)) => {
                std::ptr::eq(left.syntax, right.syntax)
                    && Rc::ptr_eq(&left.captured, &right.captured)
            }
            (Self::Config(left), Self::Config(right)) => left == right,
            (Self::Route(left), Self::Route(right)) => Rc::ptr_eq(left, right),
            (Self::Service(left), Self::Service(right)) => Rc::ptr_eq(left, right),
            _ => false,
        }
    }

    /// The value after two branches that both started with the same one.
    pub(super) fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::App(left), Self::App(right)) if left.id == right.id => {
                Self::App(left.join(right))
            }
            (Self::Scope(left), Self::Scope(right)) if left.id == right.id => {
                Self::Scope(left.join(right))
            }
            (Self::Resource(left), Self::Resource(right)) if left.id == right.id => {
                Self::Resource(left.join(right))
            }
            (Self::Unknown(left), Self::Unknown(right)) => Self::Unknown(Unknown {
                origin: left.origin.filter(|_| has_same_origin(&left, &right)),
                ..left
            }),
            (Self::List(left), Self::List(right)) if left.len() == right.len() => Self::List(
                left.into_iter()
                    .zip(right)
                    .map(|(left, right)| left.join(right))
                    .collect(),
            ),
            (left, right) => Self::one_of(vec![left, right]),
        }
    }
}

fn has_same_origin(left: &Unknown<'_>, right: &Unknown<'_>) -> bool {
    match (left.origin, right.origin) {
        (Some(left), Some(right)) => std::ptr::eq(left.syntax, right.syntax),
        (None, None) => true,
        _ => false,
    }
}
