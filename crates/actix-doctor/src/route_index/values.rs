use std::rc::Rc;

use syn::ExprClosure;
use web_doctor_core::SourceSpan;

use crate::routing::guards::Guards;
use crate::routing::services::{
    Answer, App, Cause, DefaultServices, Expression, Resolved, Resource, Route, RouteEntry, Scope,
    Service, Setup,
};

use super::bindings::Binding;
use super::calls::Receiver;
use super::ordered::Ordered;
use super::types::TypeKey;

const MAX_ALTERNATIVES: usize = 16;

#[derive(Clone)]
pub(super) enum Value<'a> {
    Unknown(Unknown<'a>),
    Text(Rc<str>),
    Guard(Guards),
    Functions(Vec<usize>),
    Closure(Closure<'a>),
    Config(usize),
    App(Group<'a>),
    Scope(Group<'a>),
    Resource(Endpoint<'a>),
    Route(Rc<Route<'a>>),
    Service(Rc<Service<'a>>),
    SwaggerUi(Vec<Service<'a>>),
    List(Ordered<Value<'a>>),
    Failure,
    OneOf(Vec<Value<'a>>),
}

#[derive(Clone)]
pub(super) struct Unknown<'a> {
    pub(super) cause: Cause,
    pub(super) origin: Option<Expression<'a>>,
    pub(super) ty: Option<Rc<TypeKey>>,
}

#[derive(Clone)]
pub(super) struct Closure<'a> {
    pub(super) syntax: &'a ExprClosure,
    pub(super) function: usize,
    pub(super) captured: Rc<[Binding<'a>]>,
}

#[derive(Clone)]
pub(super) struct Group<'a> {
    pub(super) id: usize,
    pub(super) function: usize,
    pub(super) span: SourceSpan,
    pub(super) path: Resolved<String>,
    pub(super) path_span: SourceSpan,
    pub(super) guards: Guards,
    pub(super) services: Ordered<Service<'a>>,
    pub(super) setup: Arguments<'a>,
    pub(super) default_services: DefaultServices,
    pub(super) may_be_another: bool,
}

#[derive(Clone)]
pub(super) struct Endpoint<'a> {
    pub(super) id: usize,
    pub(super) span: SourceSpan,
    pub(super) paths: Resolved<Vec<String>>,
    pub(super) path_span: SourceSpan,
    pub(super) guards: Guards,
    pub(super) routes: Ordered<RouteEntry<'a>>,
    pub(super) setup: Arguments<'a>,
    pub(super) default_services: DefaultServices,
}

#[derive(Clone, Default)]
pub(super) struct Arguments<'a> {
    pub(super) app_data: Ordered<Expression<'a>>,
    pub(super) layers: Ordered<Expression<'a>>,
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
            default_services: DefaultServices::default(),
            may_be_another: false,
        }
    }

    pub(super) fn absorb(&mut self, config: Self) {
        self.services.append(config.services);
        self.setup.app_data.append(config.setup.app_data);
        for default in config.default_services.iter() {
            self.default_services.set(default.clone());
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.services.is_empty()
            && self.setup.app_data.is_empty()
            && self.default_services.is_empty()
    }

    pub(super) fn join(mut self, other: Self) -> Self {
        self.default_services.join(other.default_services);
        Self {
            guards: join_guards(&self.guards, &other.guards),
            services: self.services.join(other.services),
            setup: self.setup.join(other.setup),
            may_be_another: self.may_be_another || other.may_be_another,
            ..self
        }
    }

    pub(super) fn make_conditional(&mut self) {
        self.services.make_conditional();
        self.setup.app_data.make_conditional();
        self.setup.layers.make_conditional();
        self.default_services.make_conditional();
    }

    pub(super) fn into_app(self) -> App<'a> {
        App {
            function: self.function,
            span: self.span,
            setup: self.setup.finish(),
            services: self.services.into_entries(),
            default_services: self.default_services,
        }
    }

    pub(super) fn into_scope(self) -> Scope<'a> {
        Scope {
            path_span: self.path_span,
            guards: self.guards,
            setup: self.setup.finish(),
            services: self.services.into_entries(),
            default_services: self.default_services,
            ..Scope::new(self.span, self.path)
        }
    }
}

impl<'a> Endpoint<'a> {
    fn join(mut self, other: Self) -> Self {
        self.default_services.join(other.default_services);
        Self {
            guards: join_guards(&self.guards, &other.guards),
            routes: self.routes.join(other.routes),
            setup: self.setup.join(other.setup),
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
                default_services: self.default_services,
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

impl<'a> Value<'a> {
    pub(super) fn unknown(cause: Cause) -> Self {
        Self::Unknown(Unknown {
            cause,
            origin: None,
            ty: None,
        })
    }

    pub(super) fn without_type(self) -> Self {
        match self {
            Self::Unknown(unknown) => Self::Unknown(Unknown {
                ty: None,
                ..unknown
            }),
            value => value,
        }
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
            | Self::Failure
            | Self::OneOf(_) => return None,
        })
    }

    pub(super) fn is_builder(&self) -> bool {
        match self {
            Self::List(values) => values.iter().any(|(_, value)| value.is_builder()),
            Self::OneOf(values) => values.iter().any(Self::is_builder),
            value => value.receiver().is_some(),
        }
    }

    pub(super) fn is_text(&self) -> bool {
        match self {
            Self::Text(_) => true,
            Self::OneOf(values) => values.iter().any(Self::is_text),
            _ => false,
        }
    }

    pub(super) fn holds_app(&self) -> bool {
        match self {
            Self::App(_) => true,
            Self::List(values) => values.iter().any(|(_, value)| value.holds_app()),
            Self::OneOf(values) => values.iter().any(Self::holds_app),
            _ => false,
        }
    }

    pub(super) fn runs_code(&self) -> bool {
        match self {
            Self::Closure(_) | Self::Config(_) => true,
            Self::List(values) => values.iter().any(|(_, value)| value.runs_code()),
            Self::OneOf(values) => values.iter().any(Self::runs_code),
            _ => false,
        }
    }

    pub(super) fn into_success(self) -> Self {
        match self {
            Self::OneOf(values) => {
                let values = values.into_iter();
                Self::one_of(values.filter(|value| !matches!(value, Self::Failure)))
            }
            value => value,
        }
    }

    pub(super) fn in_wrapper(self) -> Self {
        match self {
            Self::Failure => Self::unknown(Cause::Value),
            Self::OneOf(values) => Self::one_of(values.into_iter().map(Self::in_wrapper)),
            value => value,
        }
    }

    pub(super) fn one_of(values: impl IntoIterator<Item = Self>) -> Self {
        let mut alternatives: Vec<Self> = Vec::new();
        for value in values {
            let found = match value {
                Self::OneOf(values) => values,
                value => vec![value],
            };
            for value in found {
                let known = alternatives.iter_mut().find(|known| {
                    known.is_same(&value) || known.id().is_some_and(|id| value.id() == Some(id))
                });
                match known {
                    Some(known) => {
                        let left = std::mem::replace(known, Self::Failure);
                        *known = left.join_same(value);
                    }
                    None => alternatives.push(value),
                }
            }
        }
        let is_needed = |value: &Self| value.holds_app() || value.runs_code();
        if alternatives.len() > MAX_ALTERNATIVES && !alternatives.iter().any(is_needed) {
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

    pub(super) fn id(&self) -> Option<usize> {
        match self {
            Self::App(group) | Self::Scope(group) => Some(group.id),
            Self::Resource(resource) => Some(resource.id),
            _ => None,
        }
    }

    fn join_same(self, other: Self) -> Self {
        match (self, other) {
            (Self::App(left), Self::App(right)) => Self::App(left.join(right)),
            (Self::Scope(left), Self::Scope(right)) => Self::Scope(left.join(right)),
            (Self::Resource(left), Self::Resource(right)) => Self::Resource(left.join(right)),
            (Self::List(left), Self::List(right)) => Self::List(left.join(right)),
            (left, _) => left,
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unknown(left), Self::Unknown(right)) => {
                left.cause == right.cause && has_same_origin(left, right)
            }
            (Self::Failure, Self::Failure) => true,
            (Self::List(left), Self::List(right)) => left.is_same(right),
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

    pub(super) fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown(left), Self::Unknown(right)) => Self::Unknown(Unknown {
                origin: left.origin.filter(|_| has_same_origin(&left, &right)),
                ty: left.ty.filter(|ty| right.ty.as_ref() == Some(ty)),
                cause: left.cause,
            }),
            (Self::List(left), Self::List(right)) if left.len() == right.len() => {
                Self::List(left.join_places(right, Self::join))
            }
            (Self::List(left), Self::List(right)) => Self::List(left.join(right)),
            (left, right) => Self::one_of([left, right]),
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
