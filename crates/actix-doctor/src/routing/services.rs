use std::fmt;

use syn::spanned::Spanned;
use syn::Expr;
use web_doctor_core::SourceSpan;

use super::guards::{Guards, Method, MethodSet};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct App<'a> {
    pub(crate) function: usize,
    pub(crate) span: SourceSpan,
    pub(crate) setup: Setup<'a>,
    pub(crate) services: Vec<Service<'a>>,
    pub(crate) default_services: DefaultServices,
}

/// `configure`, tuples, `services!` and `Vec` add their members to the surrounding list.
/// `default_service` and `external_resource` add no entry. `#[scope]` adds none either, because it
/// only puts its prefix before the path of each macro.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Service<'a> {
    Scope(Scope<'a>),
    Files(Files),
    Resource(Resource<'a>),
    Unresolved(Unresolved),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unresolved {
    pub(crate) span: SourceSpan,
    pub(crate) cause: Cause,
    pub(crate) source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Cause {
    Parameter,
    OutsideWorkspace,
    SeveralFunctions,
    UnknownMethod,
    Macro,
    CustomService,
    Value,
    Recursion,
    TooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Always,
    Conditional,
}

impl Presence {
    pub(crate) fn and(self, other: Self) -> Self {
        match self {
            Self::Always => other,
            Self::Conditional => self,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Resolved<T> {
    Known(T),
    Unknown,
}

impl Resolved<String> {
    fn into_list(self) -> Resolved<Vec<String>> {
        match self {
            Self::Known(text) => Resolved::Known(vec![text]),
            Self::Unknown => Resolved::Unknown,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Expression<'a> {
    pub(crate) syntax: &'a Expr,
    pub(crate) function: usize,
    pub(crate) presence: Presence,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Setup<'a> {
    /// The last value of a type wins.
    pub(crate) app_data: Vec<Expression<'a>>,
    /// The last one runs first.
    pub(crate) layers: Vec<Expression<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handler {
    pub(crate) name: String,
    pub(crate) functions: Vec<usize>,
}

/// Actix keeps the last default service of a node, so several stand for branches or `cfg`. Without
/// a certain one, Actix can answer by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DefaultServices(Vec<DefaultService>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DefaultService {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) handler: Handler,
}

impl App<'_> {
    pub(crate) fn visit_functions(&mut self, visit: &mut dyn FnMut(&mut usize)) {
        visit(&mut self.function);
        self.setup.visit_functions(visit);
        self.default_services.visit_functions(visit);
        visit_services(&mut self.services, visit);
    }
}

fn visit_services(services: &mut [Service<'_>], visit: &mut dyn FnMut(&mut usize)) {
    for service in services {
        match service {
            Service::Scope(scope) => {
                scope.setup.visit_functions(visit);
                scope.default_services.visit_functions(visit);
                visit_services(&mut scope.services, visit);
            }
            Service::Resource(resource) => {
                resource.setup.visit_functions(visit);
                if let Answer::Routes {
                    routes,
                    default_services,
                } = &mut resource.answer
                {
                    default_services.visit_functions(visit);
                    for entry in routes {
                        if let RouteEntry::Route(route) = entry {
                            route.setup.visit_functions(visit);
                            let handler = route.handler.iter_mut();
                            handler
                                .flat_map(|handler| &mut handler.functions)
                                .for_each(&mut *visit);
                        }
                    }
                }
            }
            Service::Files(_) | Service::Unresolved(_) => {}
        }
    }
}

impl Setup<'_> {
    fn visit_functions(&mut self, visit: &mut dyn FnMut(&mut usize)) {
        let expressions = self.app_data.iter_mut().chain(&mut self.layers);
        expressions
            .map(|expression| &mut expression.function)
            .for_each(visit);
    }
}

impl DefaultServices {
    fn visit_functions(&mut self, visit: &mut dyn FnMut(&mut usize)) {
        let handlers = self.0.iter_mut().map(|default| &mut default.handler);
        handlers
            .flat_map(|handler| &mut handler.functions)
            .for_each(visit);
    }

    pub(crate) fn set(&mut self, default: DefaultService) {
        match default.presence {
            Presence::Always => self.0 = vec![default],
            Presence::Conditional => self.join(Self(vec![default])),
        }
    }

    pub(crate) fn join(&mut self, other: Self) {
        if *self == other {
            return;
        }
        for default in other.0 {
            let is_same = |known: &DefaultService| {
                known.span == default.span && known.handler == default.handler
            };
            if !self.0.iter().any(is_same) {
                self.0.push(default);
            }
        }
        self.make_conditional();
    }

    pub(crate) fn make_conditional(&mut self) {
        for default in &mut self.0 {
            default.presence = Presence::Conditional;
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &DefaultService> {
        self.0.iter()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scope<'a> {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) prefix: Resolved<String>,
    pub(crate) path_span: SourceSpan,
    pub(crate) guards: Guards,
    pub(crate) setup: Setup<'a>,
    pub(crate) services: Vec<Service<'a>>,
    pub(crate) default_services: DefaultServices,
}

/// `actix_files::Files::new(mount, directory)`, which answers 404 for a missing file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Files {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) mount: Resolved<String>,
    pub(crate) path_span: SourceSpan,
    pub(crate) guards: Guards,
}

/// Only these guards let a request fall through to a later service. Once they pass, the resource
/// answers.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Resource<'a> {
    pub(crate) span: SourceSpan,
    pub(crate) attribute_registered_at: Option<SourceSpan>,
    pub(crate) presence: Presence,
    pub(crate) paths: Resolved<Vec<String>>,
    pub(crate) path_span: SourceSpan,
    pub(crate) guards: Guards,
    pub(crate) setup: Setup<'a>,
    pub(crate) answer: Answer<'a>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Answer<'a> {
    Routes {
        routes: Vec<RouteEntry<'a>>,
        default_services: DefaultServices,
    },
    Redirect,
    Service,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RouteEntry<'a> {
    Route(Route<'a>),
    Unresolved(Unresolved),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Route<'a> {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) guards: Guards,
    pub(crate) setup: Setup<'a>,
    /// `None` without a call to `to`, when Actix answers 404.
    pub(crate) handler: Option<Handler>,
}

impl PartialEq for Expression<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.syntax, other.syntax)
            && self.function == other.function
            && self.presence == other.presence
    }
}

impl fmt::Debug for Expression<'_> {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        let start = self.syntax.span().start();
        text.debug_struct("Expression")
            .field("function", &self.function)
            .field("line", &start.line)
            .field("presence", &self.presence)
            .finish_non_exhaustive()
    }
}

impl Cause {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Parameter => "Parameter",
            Self::OutsideWorkspace => "OutsideWorkspace",
            Self::SeveralFunctions => "SeveralFunctions",
            Self::UnknownMethod => "UnknownMethod",
            Self::Macro => "Macro",
            Self::CustomService => "CustomService",
            Self::Value => "Value",
            Self::Recursion => "Recursion",
            Self::TooLarge => "TooLarge",
        }
    }
}

impl<'a> Scope<'a> {
    pub(crate) fn new(span: SourceSpan, prefix: Resolved<String>) -> Self {
        Self {
            path_span: span.clone(),
            span,
            presence: Presence::Always,
            prefix,
            guards: Guards::none(),
            setup: Setup::default(),
            services: Vec::new(),
            default_services: DefaultServices::default(),
        }
    }
}

impl Files {
    pub(crate) fn new(span: SourceSpan, mount: Resolved<String>) -> Self {
        Self {
            path_span: span.clone(),
            span,
            presence: Presence::Always,
            mount,
            guards: Guards::none(),
        }
    }
}

impl<'a> Resource<'a> {
    pub(crate) fn new(span: SourceSpan, paths: Resolved<Vec<String>>) -> Self {
        Self {
            path_span: span.clone(),
            span,
            attribute_registered_at: None,
            presence: Presence::Always,
            paths,
            guards: Guards::none(),
            setup: Setup::default(),
            answer: Answer::Routes {
                routes: Vec::new(),
                default_services: DefaultServices::default(),
            },
        }
    }

    /// `App::route(path, route)`, the same call on `Scope` and `ServiceConfig`, or one method
    /// attribute such as `#[get(path)]`.
    ///
    /// Each one registers its own resource and moves every guard of the route to it. `#[routes]`
    /// registers one resource for each attribute.
    pub(crate) fn from_route(
        span: SourceSpan,
        path: Resolved<String>,
        mut route: Route<'a>,
    ) -> Self {
        let guards = std::mem::replace(&mut route.guards, Guards::none());
        let presence = std::mem::replace(&mut route.presence, Presence::Always);
        Self {
            presence,
            guards,
            answer: Answer::Routes {
                routes: vec![RouteEntry::Route(route)],
                default_services: DefaultServices::default(),
            },
            ..Self::new(span, path.into_list())
        }
    }

    pub(crate) fn from_service(span: SourceSpan, paths: Resolved<Vec<String>>) -> Self {
        Self {
            answer: Answer::Service,
            ..Self::new(span, paths)
        }
    }

    pub(crate) fn redirect(span: SourceSpan, from: Resolved<String>) -> Self {
        Self {
            answer: Answer::Redirect,
            ..Self::new(span, from.into_list())
        }
    }

    /// The page or a document of a `SwaggerUi`, which only answers GET.
    pub(crate) fn swagger(span: SourceSpan, path: Resolved<String>) -> Self {
        Self {
            guards: Guards::method("GET"),
            ..Self::from_service(span, path.into_list())
        }
    }

    pub(crate) fn routes(&self) -> &[RouteEntry<'a>] {
        match &self.answer {
            Answer::Routes { routes, .. } => routes,
            Answer::Redirect | Answer::Service => &[],
        }
    }

    pub(crate) fn methods_with_a_handler(&self) -> MethodSet {
        match &self.answer {
            Answer::Routes {
                routes,
                default_services,
            } if default_services.is_empty() => {
                routes
                    .iter()
                    .fold(MethodSet::none(), |methods, entry| match entry {
                        RouteEntry::Route(route) => {
                            methods.union(route.guards.methods_that_may_pass())
                        }
                        RouteEntry::Unresolved(_) => MethodSet::Every,
                    })
            }
            Answer::Routes { .. } | Answer::Redirect | Answer::Service => MethodSet::Every,
        }
    }

    pub(crate) fn always_handles(&self, method: Method<'_>) -> bool {
        match &self.answer {
            Answer::Routes { routes, .. } => routes.iter().any(|entry| match entry {
                RouteEntry::Route(route) => route.methods_always_taken().contains(method),
                RouteEntry::Unresolved(_) => false,
            }),
            Answer::Redirect | Answer::Service => true,
        }
    }
}

impl Route<'_> {
    pub(crate) fn new(span: SourceSpan, guards: Guards) -> Self {
        Self {
            span,
            presence: Presence::Always,
            guards,
            setup: Setup::default(),
            handler: None,
        }
    }

    pub(crate) fn methods_always_taken(&self) -> MethodSet {
        always_taken(self.presence, &self.guards)
    }
}

pub(crate) fn always_taken(presence: Presence, guards: &Guards) -> MethodSet {
    match presence {
        Presence::Always => guards.methods_that_always_pass(),
        Presence::Conditional => MethodSet::none(),
    }
}
