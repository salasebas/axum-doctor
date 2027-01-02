//! Lists routes as text, in the order of their registration.

use std::fmt::Write;

use web_doctor_core::SourceSpan;
use web_doctor_engine::route_line;

use crate::routing::guards::Guards;
use crate::routing::services::{
    Answer, App, DefaultService, Fallback, Files, Presence, Resolved, Resource, RouteEntry,
    Service, Unresolved,
};

use super::sources::Sources;
use super::RouteIndex;

const UNKNOWN_PATH: &str = "<unknown>";

pub(super) fn index(sources: &Sources<'_>, index: &RouteIndex<'_>) -> String {
    let mut text = String::new();
    let package = |app: &App<'_>| {
        let function = &sources.functions.functions[app.function];
        function.file.package.clone()
    };
    let mut partial: Vec<String> = Vec::new();
    for app in index.apps.iter().chain(&index.detached) {
        let package = package(app);
        if !List::of(app).unresolved.is_empty() && !partial.contains(&package) {
            let _ = writeln!(text, "Route coverage is partial for package `{package}`.");
            partial.push(package);
        }
    }
    for app in &index.apps {
        let _ = writeln!(text, "App created at {}:{}", app.span.file, app.span.line);
        text.push_str(&registrations(app));
    }
    for app in &index.detached {
        let name = sources.function_name(app.function);
        let _ = writeln!(
            text,
            "Registered by `{name}` at {}:{}, which no app in the scan reaches",
            app.span.file, app.span.line
        );
        text.push_str(&registrations(app));
    }
    text
}

pub(super) fn registrations(app: &App<'_>) -> String {
    let list = List::of(app);
    [list.routes, list.fallbacks, list.unresolved]
        .concat()
        .concat()
}

pub(super) fn count_routes(app: &App<'_>) -> usize {
    List::of(app).routes.len()
}

#[derive(Default)]
struct List {
    routes: Vec<String>,
    fallbacks: Vec<String>,
    unresolved: Vec<String>,
}

#[derive(Clone)]
struct Around {
    prefix: String,
    guards: Guards,
    presence: Presence,
}

impl Around {
    fn with(&self, guards: &Guards, presence: Presence) -> Self {
        Self {
            prefix: self.prefix.clone(),
            guards: self.guards.and(guards),
            presence: if presence == Presence::Conditional {
                presence
            } else {
                self.presence
            },
        }
    }

    fn details(&self) -> String {
        let presence = match self.presence {
            Presence::Always => "always",
            Presence::Conditional => "conditional",
        };
        let guard = if self.guards.has_custom() {
            "custom"
        } else {
            "none"
        };
        format!("presence={presence} custom_guard={guard}")
    }
}

impl List {
    fn of(app: &App<'_>) -> Self {
        let mut list = Self::default();
        let around = Around {
            prefix: String::new(),
            guards: Guards::none(),
            presence: Presence::Always,
        };
        list.add_services(&app.services, &around);
        list.add_default(app.default_service.as_ref(), &around);
        list
    }

    fn add_services(&mut self, services: &[Service<'_>], around: &Around) {
        for service in services {
            match service {
                Service::Scope(scope) => {
                    let mut around = around.with(&scope.guards, scope.presence);
                    around.prefix = joined(&around.prefix, &scope.prefix);
                    self.add_services(&scope.services, &around);
                    self.add_default(scope.default_service.as_ref(), &around);
                }
                Service::Files(files) => self.add_files(files, around),
                Service::Resource(resource) => self.add_resource(resource, around),
                Service::Unresolved(unresolved) => self.add_unresolved(unresolved, around),
            }
        }
    }

    fn add_files(&mut self, files: &Files, around: &Around) {
        let around = around.with(&files.guards, files.presence);
        let path = joined(&around.prefix, &files.mount);
        self.routes.push(route_line(
            "FILES",
            &path,
            "-",
            &around.details(),
            &files.span,
        ));
    }

    fn add_resource(&mut self, resource: &Resource<'_>, around: &Around) {
        let around = around.with(&resource.guards, resource.presence);
        let paths = match &resource.paths {
            Resolved::Known(paths) => paths
                .iter()
                .map(|path| joined(&around.prefix, &Resolved::Known(path.clone())))
                .collect(),
            Resolved::Unknown => vec![joined(&around.prefix, &Resolved::Unknown)],
        };
        for path in &paths {
            match &resource.answer {
                Answer::Redirect => self.add_route(path, "redirect", &around, &resource.span),
                Answer::Service => self.add_route(path, "service", &around, &resource.span),
                Answer::Routes { routes, .. } => {
                    for entry in routes {
                        if let RouteEntry::Route(route) = entry {
                            let around = around.with(&route.guards, route.presence);
                            let handler = route.handler.as_ref();
                            let name = handler.map_or("-", |handler| &handler.name);
                            self.add_route(path, name, &around, &route.span);
                        }
                    }
                }
            }
        }
        let place = Around {
            prefix: paths.join(","),
            ..around.clone()
        };
        if let Answer::Routes { routes, fallback } = &resource.answer {
            for entry in routes {
                if let RouteEntry::Unresolved(unresolved) = entry {
                    self.add_unresolved(unresolved, &place);
                }
            }
            if let Fallback::Custom(default) = fallback {
                self.add_default(Some(default), &place);
            }
        }
    }

    fn add_route(&mut self, path: &str, handler: &str, around: &Around, span: &SourceSpan) {
        let details = around.details();
        for method in around.guards.method_names() {
            self.routes
                .push(route_line(method, path, handler, &details, span));
        }
    }

    fn add_default(&mut self, default: Option<&DefaultService>, around: &Around) {
        if let Some(default) = default {
            let details = around.with(&Guards::none(), default.presence).details();
            self.fallbacks.push(route_line(
                "FALLBACK",
                &place(&around.prefix),
                &default.handler.name,
                &details,
                &default.span,
            ));
        }
    }

    fn add_unresolved(&mut self, unresolved: &Unresolved, around: &Around) {
        self.unresolved.push(route_line(
            "UNRESOLVED",
            unresolved.cause.as_str(),
            &unresolved.source,
            &format!("in={}", place(&around.prefix)),
            &unresolved.span,
        ));
    }
}

fn place(prefix: &str) -> String {
    if prefix.is_empty() { "-" } else { prefix }.to_owned()
}

fn joined(prefix: &str, path: &Resolved<String>) -> String {
    match path {
        Resolved::Known(path) if path.is_empty() || path.starts_with('/') => {
            format!("{prefix}{path}")
        }
        Resolved::Known(path) => format!("{prefix}/{path}"),
        Resolved::Unknown => format!("{prefix}{UNKNOWN_PATH}"),
    }
}
