use std::fmt;

use syn::spanned::Spanned;
use syn::Expr;
use web_doctor_core::SourceSpan;

use super::guards::{Guards, Method, MethodSet};

/// One `App::new()` and everything registered on it.
#[derive(Debug, Clone)]
pub(crate) struct App<'a> {
    /// The function that creates it, as a position in `FunctionIndex::functions`.
    pub(crate) function: usize,
    pub(crate) span: SourceSpan,
    pub(crate) setup: Setup<'a>,
    pub(crate) services: Vec<Service<'a>>,
    pub(crate) default_service: Option<DefaultService>,
}

/// One entry in the ordered list of an `App`, a `Scope` or a `ServiceConfig`.
///
/// `configure`, tuples, `services!` and `Vec` add their members to the surrounding list.
/// `default_service` and `external_resource` add no entry. `#[scope]` adds none either, because it
/// only puts its prefix before the path of each macro.
#[derive(Debug, Clone)]
pub(crate) enum Service<'a> {
    Scope(Scope<'a>),
    Files(Files),
    Resource(Resource<'a>),
    /// Anything may be registered here, or nothing.
    Unresolved(Unresolved),
}

/// A registration that the analyzer cannot read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unresolved {
    pub(crate) span: SourceSpan,
    pub(crate) cause: Cause,
    /// The source text that could not be read, on one line.
    pub(crate) source: String,
}

/// Why a registration cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Cause {
    /// A parameter that no caller in the workspace gives a known value.
    Parameter,
    /// A function or type of a crate that is not part of the scan.
    OutsideWorkspace,
    /// Several functions have the name.
    SeveralFunctions,
    /// A method of a value whose type is not known, such as a trait object.
    UnknownMethod,
    /// A macro call, or a function that another macro rewrites.
    Macro,
    /// A type of the workspace that registers itself.
    CustomService,
    /// Any other value that is not known before the program runs.
    Value,
    /// A function that calls itself.
    Recursion,
    /// The calls are nested too deeply, or there are too many of them.
    TooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Always,
    /// Registered under `cfg`, a branch or a loop.
    Conditional,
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

/// The syntax of an argument, and the function whose names it uses.
#[derive(Clone, Copy)]
pub(crate) struct Expression<'a> {
    pub(crate) syntax: &'a Expr,
    /// Position in `FunctionIndex::functions`.
    pub(crate) function: usize,
    pub(crate) presence: Presence,
}

/// What a node adds to the requests it takes. Both lists keep the order of the calls.
#[derive(Debug, Clone, Default)]
pub(crate) struct Setup<'a> {
    /// The argument of each `app_data`. The last value of a type wins.
    pub(crate) app_data: Vec<Expression<'a>>,
    /// The argument of each `wrap` and `wrap_fn`. The last one runs first.
    pub(crate) layers: Vec<Expression<'a>>,
}

/// What answers a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handler {
    pub(crate) name: String,
    /// Positions in `FunctionIndex::functions`. A closure lists the functions it calls.
    pub(crate) functions: Vec<usize>,
}

/// The service that answers what no other one of the node takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DefaultService {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) handler: Handler,
}

/// `web::scope(prefix)`.
#[derive(Debug, Clone)]
pub(crate) struct Scope<'a> {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) prefix: Resolved<String>,
    pub(crate) path_span: SourceSpan,
    pub(crate) guards: Guards,
    pub(crate) setup: Setup<'a>,
    pub(crate) services: Vec<Service<'a>>,
    pub(crate) default_service: Option<DefaultService>,
}

/// `actix_files::Files::new(mount, directory)`, which answers 404 for a missing file.
#[derive(Debug, Clone)]
pub(crate) struct Files {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) mount: Resolved<String>,
    pub(crate) path_span: SourceSpan,
    pub(crate) guards: Guards,
}

/// A node that matches whole paths, and what answers there.
///
/// Only these guards let a request fall through to a later service. Once they pass, the resource
/// answers.
#[derive(Debug, Clone)]
pub(crate) struct Resource<'a> {
    pub(crate) span: SourceSpan,
    /// Where `service` names the handler, when a method attribute makes the resource.
    pub(crate) attribute_registered_at: Option<SourceSpan>,
    pub(crate) presence: Presence,
    pub(crate) paths: Resolved<Vec<String>>,
    pub(crate) path_span: SourceSpan,
    pub(crate) guards: Guards,
    pub(crate) setup: Setup<'a>,
    pub(crate) answer: Answer<'a>,
}

#[derive(Debug, Clone)]
pub(crate) enum Answer<'a> {
    /// The first route whose guards pass, or the fallback.
    Routes {
        routes: Vec<RouteEntry<'a>>,
        fallback: Fallback,
    },
    /// `web::redirect(from, to)`, for every request.
    Redirect,
    /// One service for every request, as in `web::service(paths).finish(service)`.
    Service,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fallback {
    MethodNotAllowed,
    /// The service passed to `Resource::default_service`.
    Custom(DefaultService),
}

#[derive(Debug, Clone)]
pub(crate) enum RouteEntry<'a> {
    Route(Route<'a>),
    /// Any route may be registered here, or none.
    Unresolved(Unresolved),
}

/// `web::get().to(handler)` and its variants.
#[derive(Debug, Clone)]
pub(crate) struct Route<'a> {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) guards: Guards,
    pub(crate) setup: Setup<'a>,
    /// `None` without a call to `to`, when Actix answers 404.
    pub(crate) handler: Option<Handler>,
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
            default_service: None,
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
    /// `web::resource(paths)`. The guards of its routes stay on the routes.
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
                fallback: Fallback::MethodNotAllowed,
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
                fallback: Fallback::MethodNotAllowed,
            },
            ..Self::new(span, path.into_list())
        }
    }

    /// `web::service(paths).finish(service)`.
    pub(crate) fn from_service(span: SourceSpan, paths: Resolved<Vec<String>>) -> Self {
        Self {
            answer: Answer::Service,
            ..Self::new(span, paths)
        }
    }

    /// `web::redirect(from, to)`.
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

    /// The methods that lead to a handler and not to the built-in 405 answer.
    pub(crate) fn methods_with_a_handler(&self) -> MethodSet {
        match &self.answer {
            Answer::Routes {
                routes,
                fallback: Fallback::MethodNotAllowed,
            } => routes
                .iter()
                .fold(MethodSet::none(), |methods, entry| match entry {
                    RouteEntry::Route(route) => methods.union(route.guards.methods_that_may_pass()),
                    RouteEntry::Unresolved(_) => MethodSet::Every,
                }),
            Answer::Routes {
                fallback: Fallback::Custom(_),
                ..
            }
            | Answer::Redirect
            | Answer::Service => MethodSet::Every,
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
