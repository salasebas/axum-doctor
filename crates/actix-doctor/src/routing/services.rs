use web_doctor_core::SourceSpan;

use super::guards::{Guards, Method, MethodSet};

/// One entry in the ordered list of an `App`, a `Scope` or a `ServiceConfig`.
///
/// `configure`, tuples, `services!` and `Vec` add their members to the surrounding list.
/// `default_service` and `external_resource` add no entry. `#[scope]` adds none either, because it
/// only puts its prefix before the path of each macro.
#[derive(Debug, Clone)]
pub(crate) enum Service {
    Scope(Scope),
    Files(Files),
    Resource(Resource),
    /// Anything may be registered here, or nothing.
    Unresolved(SourceSpan),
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

/// `web::scope(prefix)`.
#[derive(Debug, Clone)]
pub(crate) struct Scope {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) prefix: Resolved<String>,
    pub(crate) guards: Guards,
    pub(crate) services: Vec<Service>,
}

/// `actix_files::Files::new(mount, directory)`, which answers 404 for a missing file.
#[derive(Debug, Clone)]
pub(crate) struct Files {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) mount: Resolved<String>,
    pub(crate) guards: Guards,
}

/// A node that matches whole paths, and what answers there.
///
/// Only these guards let a request fall through to a later service. Once they pass, the resource
/// answers.
#[derive(Debug, Clone)]
pub(crate) struct Resource {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) paths: Resolved<Vec<String>>,
    pub(crate) guards: Guards,
    pub(crate) answer: Answer,
}

#[derive(Debug, Clone)]
pub(crate) enum Answer {
    /// The first route whose guards pass, or the fallback.
    Routes {
        routes: Vec<RouteEntry>,
        fallback: Fallback,
    },
    /// One service for every request, as in `web::service(paths).finish(service)`.
    Service,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fallback {
    MethodNotAllowed,
    /// The service passed to `Resource::default_service`.
    Custom,
}

#[derive(Debug, Clone)]
pub(crate) enum RouteEntry {
    Route(Route),
    /// Any route may be registered here, or none.
    Unresolved(SourceSpan),
}

/// `web::get().to(handler)` and its variants.
#[derive(Debug, Clone)]
pub(crate) struct Route {
    pub(crate) span: SourceSpan,
    pub(crate) presence: Presence,
    pub(crate) guards: Guards,
}

impl Scope {
    pub(crate) fn new(span: SourceSpan, prefix: Resolved<String>) -> Self {
        Self {
            span,
            presence: Presence::Always,
            prefix,
            guards: Guards::none(),
            services: Vec::new(),
        }
    }
}

impl Files {
    pub(crate) fn new(span: SourceSpan, mount: Resolved<String>) -> Self {
        Self {
            span,
            presence: Presence::Always,
            mount,
            guards: Guards::none(),
        }
    }
}

impl Resource {
    /// `web::resource(paths)`. The guards of its routes stay on the routes.
    pub(crate) fn new(span: SourceSpan, paths: Resolved<Vec<String>>) -> Self {
        Self {
            span,
            presence: Presence::Always,
            paths,
            guards: Guards::none(),
            answer: Answer::Routes {
                routes: Vec::new(),
                fallback: Fallback::MethodNotAllowed,
            },
        }
    }

    /// `App::route(path, route)`, and the same call on `Scope` and `ServiceConfig`.
    ///
    /// Each call registers its own resource and moves every guard of the route to it.
    pub(crate) fn from_route_call(path: Resolved<String>, route: Route) -> Self {
        Self::with_one_handler(route.span, path, route.guards, route.presence)
    }

    /// One method attribute, such as `#[get(path)]` or `#[route(path, method = "GET")]`.
    ///
    /// The guards are its methods and its `guard` options. `#[routes]` registers one resource for
    /// each attribute.
    pub(crate) fn from_macro(span: SourceSpan, path: Resolved<String>, guards: Guards) -> Self {
        Self::with_one_handler(span, path, guards, Presence::Always)
    }

    /// `web::service(paths).finish(service)` or `web::redirect(from, to)`.
    pub(crate) fn from_service(
        span: SourceSpan,
        paths: Resolved<Vec<String>>,
        guards: Guards,
    ) -> Self {
        Self {
            guards,
            answer: Answer::Service,
            ..Self::new(span, paths)
        }
    }

    fn with_one_handler(
        span: SourceSpan,
        path: Resolved<String>,
        guards: Guards,
        presence: Presence,
    ) -> Self {
        let paths = match path {
            Resolved::Known(path) => Resolved::Known(vec![path]),
            Resolved::Unknown => Resolved::Unknown,
        };
        let handler = Route::new(span.clone(), Guards::none());
        Self {
            presence,
            guards,
            answer: Answer::Routes {
                routes: vec![RouteEntry::Route(handler)],
                fallback: Fallback::MethodNotAllowed,
            },
            ..Self::new(span, paths)
        }
    }

    pub(super) fn routes(&self) -> &[RouteEntry] {
        match &self.answer {
            Answer::Routes { routes, .. } => routes,
            Answer::Service => &[],
        }
    }

    /// The methods that lead to a handler and not to the built-in 405 answer.
    pub(super) fn methods_with_a_handler(&self) -> MethodSet {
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
                fallback: Fallback::Custom,
                ..
            }
            | Answer::Service => MethodSet::Every,
        }
    }

    pub(super) fn always_handles(&self, method: Method<'_>) -> bool {
        match &self.answer {
            Answer::Routes { routes, .. } => routes.iter().any(|entry| match entry {
                RouteEntry::Route(route) => route.methods_always_taken().contains(method),
                RouteEntry::Unresolved(_) => false,
            }),
            Answer::Service => true,
        }
    }
}

impl Route {
    pub(crate) fn new(span: SourceSpan, guards: Guards) -> Self {
        Self {
            span,
            presence: Presence::Always,
            guards,
        }
    }

    pub(super) fn methods_always_taken(&self) -> MethodSet {
        always_taken(self.presence, &self.guards)
    }
}

pub(super) fn always_taken(presence: Presence, guards: &Guards) -> MethodSet {
    match presence {
        Presence::Always => guards.methods_that_always_pass(),
        Presence::Conditional => MethodSet::none(),
    }
}
