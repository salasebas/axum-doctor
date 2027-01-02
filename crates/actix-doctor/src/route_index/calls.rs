#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Constructor {
    App,
    Server,
    Scope,
    Resource,
    Route(Option<&'static str>),
    RouteForMethod,
    RouteTo,
    Service,
    Redirect,
    Files,
    SwaggerUi,
    MethodGuard(&'static str),
    GuardForMethod,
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

pub(super) fn method_of_constant(path: &[&str]) -> Option<&'static str> {
    let [.., "Method", name] = path else {
        return None;
    };
    METHODS
        .iter()
        .map(|(.., method)| *method)
        .find(|method| method == name)
}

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

impl Receiver {
    pub(super) fn type_name(self) -> Option<&'static str> {
        match self {
            Self::App => Some("App"),
            Self::Scope => Some("Scope"),
            Self::Config => Some("ServiceConfig"),
            Self::Resource => Some("Resource"),
            Self::Route => Some("Route"),
            Self::Files | Self::Service | Self::SwaggerUi | Self::Guard => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    AddRoute,
    AddRouteEntry,
    AddHandler(Option<&'static str>),
    AddService,
    AddServiceFromClosure,
    Configure,
    SetDefaultService,
    AddData,
    AddLayer,
    AddGuard,
    AddMethod,
    SetHandler,
    OrGuard,
    AndGuard,
    AddDocument,
    SplitApp,
    Keep,
}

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
        | (
            Files,
            "default_handler"
            | "disable_content_disposition"
            | "files_listing_renderer"
            | "follow_symlinks"
            | "hidden_files_policy"
            | "index_file"
            | "method_guard"
            | "mime_override"
            | "path_filter"
            | "prefer_utf8"
            | "read_mode_threshold"
            | "redirect_to_slash_directory"
            | "show_files_listing"
            | "try_compressed"
            | "use_etag"
            | "use_guards"
            | "use_hidden_files"
            | "use_last_modified"
            | "with_permanent_redirect",
        )
        | (
            Service,
            "finish" | "name" | "permanent" | "see_other" | "temporary" | "to"
            | "using_status_code",
        ) => Effect::Keep,
        _ => return None,
    })
}
