//! Applies the calls that register services, routes, guards and handlers.

use std::rc::Rc;

use proc_macro2::Span;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprMethodCall, Path};
use web_doctor_core::rust_rules::is_test_only_expr;
use web_doctor_core::SourceSpan;
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::guards::Guards;
use crate::routing::services::{
    Cause, DefaultService, Expression, Files, Handler, Presence, Resolved, Resource, Route,
    RouteEntry, Service, Unresolved,
};

use super::calls::{Constructor, Effect};
use super::evaluate::{Argument, Evaluator};
use super::macros::{has_other_macro, MethodAttribute};
use super::sources::source_text;
use super::values::{Arguments, Endpoint, Group, Ordered, Registered, Value};

impl<'a> Evaluator<'a> {
    pub(super) fn construct(
        &mut self,
        constructor: Constructor,
        call: &'a ExprCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let span = self.start(expr);
        let mut arguments = self.arguments(&call.args)?.into_iter();
        let first = arguments.next();
        let path_span = first
            .as_ref()
            .map_or_else(|| span.clone(), |first| self.start(first.syntax));
        Some(match constructor {
            Constructor::App => {
                let id = self.next_number();
                let path = Resolved::Known(String::new());
                Value::App(Group::new(id, self.function, span, path, path_span))
            }
            Constructor::Server => {
                self.serve(first?, expr);
                self.unknown(Cause::Value, expr)
            }
            Constructor::Scope => {
                let id = self.next_number();
                let path = self.path_text(first);
                Value::Scope(Group::new(id, self.function, span, path, path_span))
            }
            Constructor::Resource => Value::Resource(Endpoint {
                id: self.next_number(),
                span,
                paths: self.path_texts(first),
                path_span,
                guards: Guards::none(),
                routes: Ordered::default(),
                setup: Arguments::default(),
                default_service: None,
            }),
            Constructor::Route(method) => route(Route::new(
                span,
                method.map_or_else(Guards::none, Guards::method),
            )),
            Constructor::RouteForMethod => {
                let guards = first.map_or_else(Guards::custom, |first| method_guard(first.syntax));
                route(Route::new(span, guards))
            }
            Constructor::RouteTo => route(Route {
                handler: first.map(|first| self.handler(&first)),
                ..Route::new(span, Guards::none())
            }),
            Constructor::Service => {
                let paths = self.path_texts(first);
                service(Resource {
                    path_span,
                    ..Resource::from_service(span, paths)
                })
            }
            Constructor::Redirect => {
                let from = self.path_text(first);
                service(Resource {
                    path_span,
                    ..Resource::redirect(span, from)
                })
            }
            Constructor::Files => {
                let mount = self.path_text(first);
                Value::Service(Rc::new(Service::Files(Files {
                    path_span,
                    ..Files::new(span, mount)
                })))
            }
            Constructor::SwaggerUi => {
                let path = self.path_text(first);
                Value::SwaggerUi(vec![swagger_resource(span, path, path_span)])
            }
            Constructor::MethodGuard(method) => Value::Guard(Guards::method(method)),
            Constructor::GuardForMethod => {
                Value::Guard(first.map_or_else(Guards::custom, |first| method_guard(first.syntax)))
            }
            Constructor::GuardGroup => Value::Guard(guards_of(first)),
            Constructor::CustomGuard => Value::Guard(Guards::custom()),
        })
    }

    /// Records the app that the factory of a server makes, even when it cannot be read.
    fn serve(&mut self, factory: Argument<'a>, expr: &'a Expr) {
        let Argument { syntax, value } = factory;
        let app = self.maybe(|evaluator| evaluator.call_value(value, Vec::new(), syntax));
        if app.holds_app() {
            return self.record_apps(&app);
        }
        let (cause, origin) = match app {
            Value::Unknown(unknown) => (unknown.cause, unknown.origin),
            _ => (Cause::Value, None),
        };
        let unresolved = self.unresolved(cause, origin, syntax);
        let [id, number] = [self.next_number(), self.next_number()];
        let span = self.start(expr);
        let path = Resolved::Known(String::new());
        let mut app = Group::new(id, self.function, span.clone(), path, span);
        app.services.push(number, Service::Unresolved(unresolved));
        self.record_apps(&Value::App(app));
    }

    fn path_text(&mut self, argument: Option<Argument<'a>>) -> Resolved<String> {
        match argument.map(|argument| argument.value) {
            Some(Value::Text(text)) => Resolved::Known(text.to_string()),
            other => {
                self.note_parameter(other.as_ref());
                Resolved::Unknown
            }
        }
    }

    fn path_texts(&mut self, argument: Option<Argument<'a>>) -> Resolved<Vec<String>> {
        match argument.map(|argument| argument.value) {
            Some(Value::Text(text)) => Resolved::Known(vec![text.to_string()]),
            Some(Value::List(values)) => {
                let texts = values.iter().map(|value| match value {
                    Value::Text(text) => Some(text.to_string()),
                    _ => None,
                });
                let texts: Option<Vec<String>> = texts.collect();
                texts.map_or(Resolved::Unknown, Resolved::Known)
            }
            other => {
                self.note_parameter(other.as_ref());
                Resolved::Unknown
            }
        }
    }

    fn note_parameter(&mut self, value: Option<&Value<'a>>) {
        if let Some(Value::Unknown(unknown)) = value {
            self.outcome.depends_on_parameter |= unknown.cause == Cause::Parameter;
        }
    }

    pub(super) fn apply(
        &mut self,
        mut value: Value<'a>,
        effect: Effect,
        call: &'a ExprMethodCall,
    ) -> Option<Value<'a>> {
        match effect {
            Effect::Keep => return Some(value),
            Effect::AddData | Effect::AddLayer => {
                self.add_to_setup(&mut value, effect, call);
                return Some(value);
            }
            _ => {}
        }
        let span = self.span(call.method.span());
        let mut arguments = self.arguments(&call.args)?;
        match effect {
            Effect::Keep | Effect::AddData | Effect::AddLayer => {}
            Effect::AddRoute => {
                let mut arguments = arguments.into_iter();
                let path = arguments.next();
                let path_span = path.as_ref().map(|path| self.start(path.syntax));
                let path = self.path_text(path);
                let is_optional = arguments.len() > 1;
                for argument in arguments {
                    let mut entries = self.route_entries(argument.value, argument.syntax);
                    if is_optional {
                        entries.iter_mut().for_each(Registered::make_conditional);
                    }
                    for entry in entries {
                        let service = match entry {
                            RouteEntry::Route(route) => Service::Resource(Resource {
                                path_span: path_span.clone().unwrap_or_else(|| span.clone()),
                                ..Resource::from_route(span.clone(), path.clone(), route)
                            }),
                            RouteEntry::Unresolved(unresolved) => Service::Unresolved(unresolved),
                        };
                        self.add_service(&mut value, service);
                    }
                }
            }
            Effect::AddService => {
                let is_optional = arguments.len() > 1;
                for argument in arguments {
                    let mut services = self.services(argument.value, argument.syntax);
                    if is_optional {
                        services.iter_mut().for_each(Registered::make_conditional);
                    }
                    for service in services {
                        self.add_service(&mut value, service);
                    }
                }
            }
            Effect::AddServiceFromClosure => {
                if let Some(argument) = arguments.pop() {
                    let result = self.call_value(argument.value, Vec::new(), argument.syntax)?;
                    for service in self.services(result, argument.syntax) {
                        self.add_service(&mut value, service);
                    }
                }
            }
            Effect::Configure => {
                for argument in arguments {
                    self.configure(&mut value, argument);
                }
            }
            Effect::SetDefaultService => {
                if let Some(argument) = arguments.pop() {
                    let presence = match &argument.value {
                        Value::OneOf(_) => Presence::Conditional,
                        _ => Presence::Always,
                    };
                    let default = Some(DefaultService {
                        span,
                        presence,
                        handler: self.default_handler(&argument),
                    });
                    match &mut value {
                        Value::Resource(resource) => resource.default_service = default,
                        value => {
                            if let Some(group) = self.group(value) {
                                group.default_service = default;
                            }
                        }
                    }
                }
            }
            Effect::AddGuard => {
                let guards = guards_of(arguments.pop());
                add_guards(&mut value, &guards);
            }
            Effect::AddMethod => {
                let guards = arguments
                    .pop()
                    .map_or_else(Guards::custom, |argument| method_guard(argument.syntax));
                add_guards(&mut value, &guards);
            }
            Effect::OrGuard => {
                if let Value::Guard(guards) = &mut value {
                    *guards = guards.or(&guards_of(arguments.pop()));
                }
            }
            Effect::AndGuard => {
                if let Value::Guard(guards) = &mut value {
                    *guards = guards.and(&guards_of(arguments.pop()));
                }
            }
            Effect::AddRouteEntry => {
                let is_optional = arguments.len() > 1;
                for argument in arguments {
                    let mut entries = self.route_entries(argument.value, argument.syntax);
                    if is_optional {
                        entries.iter_mut().for_each(Registered::make_conditional);
                    }
                    for entry in entries {
                        self.add_route_entry(&mut value, entry);
                    }
                }
            }
            Effect::AddHandler(method) => {
                let handler = arguments.pop().map(|argument| self.handler(&argument));
                let guards = method.map_or_else(Guards::none, Guards::method);
                let route = Route {
                    handler,
                    ..Route::new(span, guards)
                };
                self.add_route_entry(&mut value, RouteEntry::Route(route));
            }
            Effect::SetHandler => {
                let handler = arguments.pop().map(|argument| self.handler(&argument));
                if let Value::Route(route) = &mut value {
                    Rc::make_mut(route).handler = handler;
                }
            }
            Effect::Map => {
                let Some(argument) = arguments.pop() else {
                    return Some(value);
                };
                let builder = Argument {
                    syntax: &call.receiver,
                    value,
                };
                return self.call_value(argument.value, vec![builder], argument.syntax);
            }
            Effect::AddDocument => {
                let mut arguments = arguments.into_iter();
                let path = arguments.next();
                let path_span = match &path {
                    Some(path) => self.start(path.syntax),
                    None => span.clone(),
                };
                let path = self.path_text(path);
                if let Value::SwaggerUi(services) = &mut value {
                    let page = services.len().saturating_sub(1);
                    services.insert(page, swagger_resource(span, path, path_span));
                }
            }
            Effect::SplitApp => {
                return Some(Value::List(vec![value, Value::unknown(Cause::Value)]));
            }
        }
        Some(value)
    }

    fn group<'v>(&'v mut self, value: &'v mut Value<'a>) -> Option<&'v mut Group<'a>> {
        match value {
            Value::App(group) | Value::Scope(group) => Some(group),
            Value::Config(config) => self.state.configs.get_mut(*config),
            _ => None,
        }
    }

    pub(super) fn add_service(&mut self, value: &mut Value<'a>, service: Service<'a>) {
        let number = self.next_number();
        if let Some(group) = self.group(value) {
            group.services.push(number, service);
        }
    }

    fn add_route_entry(&mut self, value: &mut Value<'a>, entry: RouteEntry<'a>) {
        let number = self.next_number();
        if let Value::Resource(resource) = value {
            resource.routes.push(number, entry);
        }
    }

    fn add_to_setup(&mut self, value: &mut Value<'a>, effect: Effect, call: &'a ExprMethodCall) {
        for syntax in call.args.iter().filter(|syntax| !is_test_only_expr(syntax)) {
            let expression = self.origin(syntax);
            let number = self.next_number();
            if let Value::Route(route) = value {
                let setup = &mut Rc::make_mut(route).setup;
                match effect {
                    Effect::AddLayer => setup.layers.push(expression),
                    _ => setup.app_data.push(expression),
                }
                continue;
            }
            let setup = match &mut *value {
                Value::Resource(resource) => &mut resource.setup,
                value => match self.group(value) {
                    Some(group) => &mut group.setup,
                    None => continue,
                },
            };
            match effect {
                Effect::AddLayer => setup.layers.push(number, expression),
                _ => setup.app_data.push(number, expression),
            }
        }
    }

    /// The expression that made the value of a variable, or the argument itself.
    fn origin(&self, syntax: &'a Expr) -> Expression<'a> {
        let variable = match ungrouped_expression(receiver_of_clone(syntax)) {
            Expr::Path(path) => path
                .path
                .get_ident()
                .and_then(|name| self.state.get(&name.to_string())),
            _ => None,
        };
        match variable {
            Some(Value::Unknown(unknown)) => unknown.origin,
            _ => None,
        }
        .unwrap_or_else(|| self.expression(syntax))
    }

    /// Adds a method call that Actix does not have to the list of its receiver.
    pub(super) fn with_unknown_call(
        &mut self,
        mut value: Value<'a>,
        call: &'a ExprMethodCall,
    ) -> Value<'a> {
        let unresolved = Unresolved {
            span: self.span(call.method.span()),
            cause: Cause::UnknownMethod,
            source: unknown_call(call),
        };
        match &mut value {
            Value::Resource(_) => {
                self.add_route_entry(&mut value, RouteEntry::Unresolved(unresolved));
            }
            Value::Route(route) => {
                let route = Rc::make_mut(route);
                route.guards = route.guards.and(&Guards::custom());
            }
            Value::SwaggerUi(services) => services.push(Service::Unresolved(unresolved)),
            value => self.add_service(value, Service::Unresolved(unresolved)),
        }
        value
    }

    pub(super) fn add_config(&mut self, span: Span) -> usize {
        let id = self.next_number();
        let span = self.span(span);
        let path = Resolved::Known(String::new());
        self.state
            .configs
            .push(Group::new(id, self.function, span.clone(), path, span));
        self.state.configs.len() - 1
    }

    fn configure(&mut self, value: &mut Value<'a>, argument: Argument<'a>) {
        if let Value::Config(config) = value {
            self.run_config(*config, argument);
            return;
        }
        let config = self.add_config(Span::call_site());
        self.run_config(config, argument);
        let config = self.state.configs.pop();
        if let (Some(config), Some(group)) = (config, self.group(value)) {
            group.absorb(config);
        }
    }

    fn run_config(&mut self, config: usize, argument: Argument<'a>) {
        let Argument { syntax, value } = argument;
        match value {
            Value::Functions(_) | Value::Closure(_) | Value::OneOf(_) => {
                let is_optional = matches!(&value, Value::OneOf(values) if values.len() == 1);
                let config = Argument {
                    syntax,
                    value: Value::Config(config),
                };
                let arguments = vec![config];
                if is_optional {
                    self.maybe(|evaluator| evaluator.call_value(value, arguments, syntax));
                } else {
                    self.call_value(value, arguments, syntax);
                }
            }
            value => {
                let (cause, origin) = match value {
                    Value::Unknown(unknown) => (unknown.cause, unknown.origin),
                    _ => (Cause::Value, None),
                };
                let unresolved = self.unresolved(cause, origin, syntax);
                self.add_unresolved_service(config, unresolved);
            }
        }
    }

    /// The services that passing this value to `service` registers.
    pub(super) fn services(&mut self, value: Value<'a>, syntax: &'a Expr) -> Vec<Service<'a>> {
        match value {
            Value::Scope(scope) => vec![Service::Scope(scope.into_scope())],
            Value::Resource(resource) => vec![Service::Resource(resource.into_resource())],
            Value::Service(service) => vec![Rc::unwrap_or_clone(service)],
            Value::SwaggerUi(services) => services,
            Value::List(values) => {
                let mut services = Vec::new();
                for value in values {
                    services.extend(self.services(value, syntax));
                }
                services
            }
            Value::OneOf(values) => {
                let mut services = Vec::new();
                for value in values {
                    services.extend(self.services(value, syntax));
                }
                services.iter_mut().for_each(Registered::make_conditional);
                services
            }
            Value::Functions(functions) => {
                let mut services = self.services_of_macros(&functions, syntax);
                if services.is_empty() {
                    let is_rewritten = functions
                        .iter()
                        .any(|function| has_other_macro(self.sources, *function));
                    let cause = if is_rewritten {
                        Cause::Macro
                    } else {
                        Cause::CustomService
                    };
                    services.push(Service::Unresolved(self.unresolved(cause, None, syntax)));
                }
                services
            }
            Value::Unknown(unknown) => {
                let unresolved = self.unresolved(unknown.cause, unknown.origin, syntax);
                vec![Service::Unresolved(unresolved)]
            }
            value => {
                self.escape(&value, Cause::Value, syntax);
                vec![Service::Unresolved(self.unresolved(
                    Cause::Value,
                    None,
                    syntax,
                ))]
            }
        }
    }

    fn services_of_macros(&mut self, functions: &[usize], syntax: &'a Expr) -> Vec<Service<'a>> {
        let sources = self.sources;
        let registered_at = self.start(syntax);
        let mut services = Vec::new();
        for &function in functions {
            for attribute in sources.method_attributes(function) {
                let mut service = self.service_of_macro(function, attribute, &registered_at);
                if functions.len() > 1 || attribute.is_conditional {
                    service.make_conditional();
                }
                services.push(service);
            }
        }
        services
    }

    fn service_of_macro(
        &mut self,
        function: usize,
        attribute: &'a MethodAttribute,
        registered_at: &SourceSpan,
    ) -> Service<'a> {
        let span = self.sources.span(function, attribute.span);
        let route = Route {
            handler: Some(Handler {
                name: self.sources.function_name(function),
                functions: vec![function],
            }),
            ..Route::new(span.clone(), attribute.guards.clone())
        };
        let path = format!("{}{}", attribute.prefix, attribute.path.value());
        let mut resource = Resource::from_route(span, Resolved::Known(path), route);
        resource.path_span = self.sources.span(function, attribute.path.span());
        resource.attribute_registered_at = Some(registered_at.clone());
        let caller = std::mem::replace(&mut self.function, function);
        resource.setup.app_data = attribute
            .app_data
            .iter()
            .map(|syntax| self.expression(syntax))
            .collect();
        resource.setup.layers = attribute
            .layers
            .iter()
            .map(|syntax| self.expression(syntax))
            .collect();
        self.function = caller;
        self.handlers.insert(function);
        Service::Resource(resource)
    }

    fn route_entries(&mut self, value: Value<'a>, syntax: &'a Expr) -> Vec<RouteEntry<'a>> {
        match value {
            Value::Route(route) => vec![RouteEntry::Route(Rc::unwrap_or_clone(route))],
            Value::OneOf(values) => {
                let mut entries = Vec::new();
                for value in values {
                    entries.extend(self.route_entries(value, syntax));
                }
                entries.iter_mut().for_each(Registered::make_conditional);
                entries
            }
            value => {
                let (cause, origin) = match value {
                    Value::Unknown(unknown) => (unknown.cause, unknown.origin),
                    _ => (Cause::Value, None),
                };
                vec![RouteEntry::Unresolved(
                    self.unresolved(cause, origin, syntax),
                )]
            }
        }
    }

    fn default_handler(&mut self, argument: &Argument<'a>) -> Handler {
        match &argument.value {
            Value::Route(route) => route.handler.clone(),
            Value::Resource(resource) => {
                let resource = resource.clone().into_resource();
                resource.routes().iter().find_map(|entry| match entry {
                    RouteEntry::Route(route) => route.handler.clone(),
                    RouteEntry::Unresolved(_) => None,
                })
            }
            _ => None,
        }
        .unwrap_or_else(|| Handler {
            name: source_text(argument.syntax),
            functions: Vec::new(),
        })
    }

    fn handler(&mut self, argument: &Argument<'a>) -> Handler {
        let mut functions = Vec::new();
        let name = self.add_handler_functions(&argument.value, &mut functions);
        self.handlers.extend(&functions);
        Handler {
            name: name.unwrap_or_else(|| source_text(argument.syntax)),
            functions,
        }
    }

    fn add_handler_functions(&self, value: &Value<'a>, found: &mut Vec<usize>) -> Option<String> {
        match value {
            Value::Functions(functions) => {
                found.extend(functions);
                let name = self.sources.function_name(*functions.first()?);
                Some(name)
            }
            Value::Closure(closure) => {
                let mut called = CalledPaths::default();
                called.visit_expr(&closure.syntax.body);
                let index = self.sources.functions;
                let caller = &index.functions[closure.function];
                for path in called.0 {
                    let functions = match index.nested(caller, path) {
                        Some(nested) => vec![nested],
                        None => index.candidates(caller, path),
                    };
                    for function in functions {
                        if !found.contains(&function) {
                            found.push(function);
                        }
                    }
                }
                Some("closure".to_owned())
            }
            Value::OneOf(values) => values
                .iter()
                .filter_map(|value| self.add_handler_functions(value, found))
                .reduce(|first, _| first),
            _ => None,
        }
    }
}

fn route(route: Route<'_>) -> Value<'_> {
    Value::Route(Rc::new(route))
}

fn swagger_resource<'a>(
    span: SourceSpan,
    path: Resolved<String>,
    path_span: SourceSpan,
) -> Service<'a> {
    Service::Resource(Resource {
        path_span,
        ..Resource::swagger(span, path)
    })
}

fn service(resource: Resource<'_>) -> Value<'_> {
    Value::Service(Rc::new(Service::Resource(resource)))
}

fn guards_of(argument: Option<Argument<'_>>) -> Guards {
    match argument.map(|argument| argument.value) {
        Some(Value::Guard(guards)) => guards,
        _ => Guards::custom(),
    }
}

/// The guard of `Method::GET`.
fn method_guard(syntax: &Expr) -> Guards {
    match ungrouped_expression(syntax) {
        Expr::Path(path) if path.path.segments.len() > 1 => {
            Guards::method(&last_segment(&path.path))
        }
        _ => Guards::custom(),
    }
}

fn add_guards(value: &mut Value<'_>, guards: &Guards) {
    let current = match value {
        Value::App(group) | Value::Scope(group) => &mut group.guards,
        Value::Resource(resource) => &mut resource.guards,
        Value::Route(route) => &mut Rc::make_mut(route).guards,
        Value::Service(service) => match Rc::make_mut(service) {
            Service::Files(files) => &mut files.guards,
            Service::Resource(resource) => &mut resource.guards,
            Service::Scope(scope) => &mut scope.guards,
            Service::Unresolved(_) => return,
        },
        _ => return,
    };
    *current = current.and(guards);
}

fn receiver_of_clone(syntax: &Expr) -> &Expr {
    match syntax {
        Expr::MethodCall(call) if call.method == "clone" => receiver_of_clone(&call.receiver),
        syntax => syntax,
    }
}

fn unknown_call(call: &ExprMethodCall) -> String {
    let arguments = call.args.iter().map(source_text).collect::<Vec<_>>();
    format!(".{}({})", call.method, arguments.join(", "))
}

#[derive(Default)]
struct CalledPaths<'a>(Vec<&'a Path>);

impl<'a> Visit<'a> for CalledPaths<'a> {
    fn visit_expr_call(&mut self, call: &'a ExprCall) {
        if let Expr::Path(function) = ungrouped_expression(&call.func) {
            self.0.push(&function.path);
        }
        visit::visit_expr_call(self, call);
    }
}
