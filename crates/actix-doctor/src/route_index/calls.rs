//! What each Actix function and builder method registers.

/// A function of Actix that starts a value the route index follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Constructor {
    App,
    /// `HttpServer::new(factory)`.
    Server,
    Scope,
    Resource,
    /// `web::route()`, or `web::get()` with its method.
    Route(Option<&'static str>),
    /// `web::method(method)`.
    RouteForMethod,
    /// `web::to(handler)`.
    RouteTo,
    /// `web::service(paths)`.
    Service,
    Redirect,
    Files,
    /// `utoipa_swagger_ui::SwaggerUi::new(path)`.
    SwaggerUi,
    /// `guard::Get()` and the other methods.
    MethodGuard(&'static str),
    /// `guard::Method(method)`.
    GuardForMethod,
    /// `guard::Any(guard)` and `guard::All(guard)`.
    GuardGroup,
    CustomGuard,
}

const METHODS: [(&str, &str, &str); 10] = [
    ("connect", "Connect", "CONNECT"),
    ("delete", "Delete", "DELETE"),
    ("get", "Get", "GET"),
    ("head", "Head", "HEAD"),
    ("options", "Options", "OPTIONS"),
    ("patch", "Patch", "PATCH"),
    ("post", "Post", "POST"),
    ("put", "Put", "PUT"),
    ("query", "Query", "QUERY"),
    ("trace", "Trace", "TRACE"),
];

/// The HTTP method of `web::get`, `Resource::get` or `#[get]`.
pub(super) fn method_named(function: &str) -> Option<&'static str> {
    METHODS
        .iter()
        .find(|(name, ..)| *name == function)
        .map(|(.., method)| *method)
}

fn method_of_guard(function: &str) -> Option<&'static str> {
    METHODS
        .iter()
        .find(|(_, name, _)| *name == function)
        .map(|(.., method)| *method)
}

/// Finds a constructor by its path from the root of its crate.
pub(super) fn constructor(path: &[&str]) -> Option<Constructor> {
    Some(match path {
        ["actix_web", "App", "new" | "default"] => Constructor::App,
        ["actix_web", "HttpServer", "new"] => Constructor::Server,
        ["actix_web", "web", "scope"]
        | ["actix_web", "Scope", "new"]
        | ["utoipa_actix_web", "scope"]
        | ["utoipa_actix_web", "scope", "scope"] => Constructor::Scope,
        ["actix_web", "web", "resource"] | ["actix_web", "Resource", "new"] => {
            Constructor::Resource
        }
        ["actix_web", "web", "route"] | ["actix_web", "Route", "new"] => Constructor::Route(None),
        ["actix_web", "web", "method"] => Constructor::RouteForMethod,
        ["actix_web", "web", "to"] => Constructor::RouteTo,
        ["actix_web", "web", "service"] => Constructor::Service,
        ["actix_web", "web", "redirect"] | ["actix_web", "web", "Redirect", "new"] => {
            Constructor::Redirect
        }
        ["actix_web", "web", method] => Constructor::Route(Some(method_named(method)?)),
        ["actix_files", "Files", "new"] => Constructor::Files,
        ["utoipa_swagger_ui", "SwaggerUi", "new"] => Constructor::SwaggerUi,
        ["actix_web", "guard", "Any" | "All"] => Constructor::GuardGroup,
        ["actix_web", "guard", "Method"] => Constructor::GuardForMethod,
        ["actix_web", "guard", name] => {
            method_of_guard(name).map_or(Constructor::CustomGuard, Constructor::MethodGuard)
        }
        _ => return None,
    })
}

/// Whether the last two names of a path can be a constructor, before it is resolved.
pub(super) fn is_constructor_name(owner: &str, name: &str) -> bool {
    match name {
        "new" | "default" => matches!(
            owner,
            "App"
                | "Files"
                | "HttpServer"
                | "Redirect"
                | "Resource"
                | "Route"
                | "Scope"
                | "SwaggerUi"
        ),
        "scope" | "resource" | "route" | "method" | "to" | "service" | "redirect" => true,
        name => owner == "guard" || method_named(name).is_some(),
    }
}

/// A value whose methods register something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Receiver {
    App,
    Scope,
    Config,
    Resource,
    Route,
    Files,
    Service,
    SwaggerUi,
    Guard,
}

/// What a method does to its receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    /// `route(path, route)`.
    AddRoute,
    /// `Resource::route(route)`.
    AddRouteEntry,
    /// `Resource::to(handler)`, or `Resource::get(handler)` with its method.
    AddHandler(Option<&'static str>),
    AddService,
    /// `UtoipaApp::openapi_service(|api| service)`.
    AddServiceFromClosure,
    Configure,
    SetDefaultService,
    AddData,
    AddLayer,
    AddGuard,
    /// `Route::method(method)`.
    AddMethod,
    /// `Route::to(handler)`.
    SetHandler,
    /// `AnyGuard::or(guard)`.
    OrGuard,
    /// `AllGuard::and(guard)`.
    AndGuard,
    /// `map(|builder| builder)` of `utoipa_actix_web`.
    Map,
    /// `SwaggerUi::url(path, api)`.
    AddDocument,
    /// `UtoipaApp::split_for_parts()`, a pair with the app first.
    SplitApp,
    /// Changes nothing that the route index follows.
    Keep,
}

/// Returns `None` for a method that Actix does not have.
pub(super) fn effect(receiver: Receiver, method: &str) -> Option<Effect> {
    use Receiver::{App, Config, Files, Guard, Resource, Route, Scope, Service, SwaggerUi};

    Some(match (receiver, method) {
        (App | Scope | Config, "route") => Effect::AddRoute,
        (App | Scope | Config, "service") => Effect::AddService,
        (App | Scope | Config, "configure") => Effect::Configure,
        (App | Scope | Config | Resource, "default_service") => Effect::SetDefaultService,
        (App | Scope | Config | Resource | Route, "app_data") => Effect::AddData,
        (App | Scope | Resource | Route, "wrap" | "wrap_fn") => Effect::AddLayer,
        (Scope | Resource | Route | Files | Service, "guard") => Effect::AddGuard,
        (App | Scope, "map") => Effect::Map,
        (App, "openapi_service") => Effect::AddServiceFromClosure,
        (App, "split_for_parts") => Effect::SplitApp,
        (SwaggerUi, "url") => Effect::AddDocument,
        (Resource, "route") => Effect::AddRouteEntry,
        (Resource, "to") => Effect::AddHandler(None),
        (Resource, method) if method_named(method).is_some() => {
            Effect::AddHandler(method_named(method))
        }
        (Route, "method") => Effect::AddMethod,
        (Route, "to") => Effect::SetHandler,
        (Guard, "or") => Effect::OrGuard,
        (Guard, "and") => Effect::AndGuard,
        (App | Scope | Config | Resource, "data" | "data_factory" | "external_resource")
        | (App, "into_utoipa_app" | "into_app" | "openapi")
        | (Resource | Scope, "name")
        | (Route, "service")
        | (SwaggerUi, "config" | "oauth")
        | (Files | Service | Guard, _)
        | (_, "as_mut" | "as_ref" | "clone" | "expect" | "into" | "to_owned" | "unwrap") => {
            Effect::Keep
        }
        _ => return None,
    })
}
