use std::rc::Rc;

use proc_macro2::Span;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprMethodCall, Path};
use web_doctor_core::rust_rules::is_test_only_expr;
use web_doctor_core::SourceSpan;
use web_doctor_engine::source_index::ungrouped_expression;

use crate::routing::guards::Guards;
use crate::routing::services::{
    Cause, DefaultService, DefaultServices, Expression, Files, Handler, Presence, Resolved,
    Resource, Route, RouteEntry, Service, Unresolved,
};

use super::calls::{method_of_constant, Constructor, Effect};
use super::evaluate::{Argument, Evaluator};
use super::functions::one_for_each_parameter;
use super::macros::{can_be_rewritten, MethodAttribute};
use super::names::Namespace;
use super::ordered::{Ordered, Registered};
use super::sources::source_text;
use super::values::{Arguments, Endpoint, Group, Value};

impl<'a> Evaluator<'a> {
    pub(super) fn construct(
        &mut self,
        constructor: Constructor,
        call: &'a ExprCall,
        expr: &'a Expr,
    ) -> Option<Value<'a>> {
        let span = self.start(expr);
        let arguments = one_for_each_parameter(self.arguments(&call.args)?);
        let first = arguments.into_iter().next();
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
                default_services: DefaultServices::default(),
            }),
            Constructor::Route(method) => route(Route::new(
                span,
                method.map_or_else(Guards::none, Guards::method),
            )),
            Constructor::RouteForMethod => {
                let guards = self.method_guard(first);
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
            Constructor::GuardForMethod => Value::Guard(self.method_guard(first)),
            Constructor::GuardGroup => Value::Guard(guards_of(first)),
            Constructor::CustomGuard => Value::Guard(Guards::custom()),
        })
    }

    fn serve(&mut self, factory: Argument<'a>, expr: &'a Expr) {
        let Argument { syntax, value, .. } = factory;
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
        let service = Service::Unresolved(unresolved);
        app.services.push(number, Presence::Always, service);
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
                let texts = values.iter().map(|(presence, value)| match value {
                    Value::Text(text) if presence == Presence::Always => Some(text.to_string()),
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
        let span = self.span(call.method.span());
        if matches!(effect, Effect::AddData | Effect::AddLayer) {
            self.add_to_setup(&mut value, effect, call)?;
            return Some(value);
        }
        let arguments = self.arguments(&call.args)?;
        match effect {
            Effect::Keep | Effect::AddData | Effect::AddLayer => {}
            Effect::AddRoute => self.add_route(&mut value, arguments, call),
            Effect::AddService => {
                for argument in arguments {
                    for service in self.services(argument.value, argument.syntax) {
                        self.add_service(&mut value, service, argument.presence);
                    }
                }
            }
            Effect::AddServiceFromClosure => {
                for argument in arguments {
                    let result = self.call_value(argument.value, Vec::new(), argument.syntax)?;
                    for service in self.services(result, argument.syntax) {
                        self.add_service(&mut value, service, argument.presence);
                    }
                }
            }
            Effect::Configure => {
                for argument in arguments {
                    self.configure(&mut value, argument);
                }
            }
            Effect::SetDefaultService => {
                for argument in arguments {
                    let defaults = self.default_services(&argument, &span);
                    let number = self.next_number();
                    let known = match &mut value {
                        Value::Resource(resource) => &mut resource.default_services,
                        value => match self.group(value) {
                            Some(group) => {
                                group.default_calls.insert(number);
                                &mut group.default_services
                            }
                            None => continue,
                        },
                    };
                    for default in defaults {
                        known.set(default);
                    }
                }
            }
            Effect::AddGuard => {
                let guards = guards_of(only(arguments));
                add_guards(&mut value, &guards);
            }
            Effect::AddMethod => {
                let guards = self.method_guard(only(arguments));
                add_guards(&mut value, &guards);
            }
            Effect::OrGuard => {
                if let Value::Guard(guards) = &mut value {
                    *guards = guards.or(&guards_of(only(arguments)));
                }
            }
            Effect::AndGuard => {
                if let Value::Guard(guards) = &mut value {
                    *guards = guards.and(&guards_of(only(arguments)));
                }
            }
            Effect::AddRouteEntry => {
                for argument in arguments {
                    for entry in self.route_entries(argument.value, argument.syntax) {
                        self.add_route_entry(&mut value, entry, argument.presence);
                    }
                }
            }
            Effect::AddHandler(method) => {
                let handler = only(arguments).map(|argument| self.handler(&argument));
                let guards = method.map_or_else(Guards::none, Guards::method);
                let route = Route {
                    handler,
                    ..Route::new(span, guards)
                };
                self.add_route_entry(&mut value, RouteEntry::Route(route), Presence::Always);
            }
            Effect::SetHandler => {
                let handler = only(arguments).map(|argument| self.handler(&argument));
                if let Value::Route(route) = &mut value {
                    Rc::make_mut(route).handler = handler;
                }
            }
            Effect::Map => {
                let Some(argument) = only(arguments) else {
                    return Some(value);
                };
                let builder = Argument {
                    syntax: &call.receiver,
                    value,
                    presence: Presence::Always,
                };
                return self.call_value(argument.value, vec![builder], argument.syntax);
            }
            Effect::AddDocument => {
                let path = one_for_each_parameter(arguments).into_iter().next();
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
                let mut pair = Ordered::default();
                for value in [value, Value::unknown(Cause::Value)] {
                    pair.push(self.next_number(), Presence::Always, value);
                }
                return Some(Value::List(pair));
            }
        }
        Some(value)
    }

    fn add_route(
        &mut self,
        value: &mut Value<'a>,
        arguments: Vec<Argument<'a>>,
        call: &'a ExprMethodCall,
    ) {
        let span = self.span(call.method.span());
        let is_path_conditional = arguments
            .first()
            .is_some_and(|path| path.presence == Presence::Conditional);
        let paths = arguments
            .iter()
            .take_while(|argument| {
                is_path_conditional && argument.presence == Presence::Conditional
            })
            .count()
            .max(1);
        let mut paths_and_routes = arguments.into_iter();
        let path = only(paths_and_routes.by_ref().take(paths).collect());
        let path_span = path
            .as_ref()
            .map_or_else(|| span.clone(), |path| self.start(path.syntax));
        let path = self.path_text(path);
        if paths_and_routes.len() == 0 {
            let unresolved = self.unresolved(Cause::Value, None, &call.receiver);
            let unresolved = Unresolved {
                span,
                source: unknown_call(call),
                ..unresolved
            };
            return self.add_service(value, Service::Unresolved(unresolved), Presence::Always);
        }
        for argument in paths_and_routes {
            for entry in self.route_entries(argument.value, argument.syntax) {
                let service = match entry {
                    RouteEntry::Route(route) => Service::Resource(Resource {
                        path_span: path_span.clone(),
                        ..Resource::from_route(span.clone(), path.clone(), route)
                    }),
                    RouteEntry::Unresolved(unresolved) => Service::Unresolved(unresolved),
                };
                self.add_service(value, service, argument.presence);
            }
        }
    }

    fn group<'v>(&'v mut self, value: &'v mut Value<'a>) -> Option<&'v mut Group<'a>> {
        match value {
            Value::App(group) | Value::Scope(group) => Some(group),
            Value::Config(config) => self.state.configs.get_mut(*config),
            _ => None,
        }
    }

    pub(super) fn add_service(
        &mut self,
        value: &mut Value<'a>,
        service: Service<'a>,
        presence: Presence,
    ) {
        let number = self.next_number();
        if let Some(group) = self.group(value) {
            group.services.push(number, presence, service);
        }
    }

    fn add_route_entry(
        &mut self,
        value: &mut Value<'a>,
        entry: RouteEntry<'a>,
        presence: Presence,
    ) {
        let number = self.next_number();
        if let Value::Resource(resource) = value {
            resource.routes.push(number, presence, entry);
        }
    }

    fn add_to_setup(
        &mut self,
        value: &mut Value<'a>,
        effect: Effect,
        call: &'a ExprMethodCall,
    ) -> Option<()> {
        let is_production = |syntax: &&Expr| !is_test_only_expr(syntax);
        let origins: Vec<_> = call
            .args
            .iter()
            .filter(is_production)
            .map(|syntax| self.origin(syntax))
            .collect();
        for (argument, origin) in self.arguments(&call.args)?.into_iter().zip(origins) {
            let presence = argument.presence;
            let expression = Expression { presence, ..origin };
            let number = self.next_number();
            let setup = match &mut *value {
                Value::Route(route) => {
                    let setup = &mut Rc::make_mut(route).setup;
                    match effect {
                        Effect::AddLayer => setup.layers.push(expression),
                        _ => setup.app_data.push(expression),
                    }
                    continue;
                }
                Value::Resource(resource) => &mut resource.setup,
                value => match self.group(value) {
                    Some(group) => &mut group.setup,
                    None => continue,
                },
            };
            match effect {
                Effect::AddLayer => setup.layers.push(number, presence, expression),
                _ => setup.app_data.push(number, presence, expression),
            }
        }
        Some(())
    }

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
                let entry = RouteEntry::Unresolved(unresolved);
                self.add_route_entry(&mut value, entry, Presence::Always);
            }
            Value::Route(route) => {
                let route = Rc::make_mut(route);
                route.guards = route.guards.and(&Guards::custom());
            }
            Value::SwaggerUi(services) => services.push(Service::Unresolved(unresolved)),
            value => self.add_service(value, Service::Unresolved(unresolved), Presence::Always),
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
        let Argument {
            syntax,
            value,
            presence,
        } = argument;
        match value {
            Value::Functions(_) | Value::Closure(_) | Value::OneOf(_) => {
                let arguments = vec![Argument {
                    syntax,
                    value: Value::Config(config),
                    presence: Presence::Always,
                }];
                match presence {
                    Presence::Always => {
                        self.call_value(value, arguments, syntax);
                    }
                    Presence::Conditional => {
                        self.maybe(|evaluator| evaluator.call_value(value, arguments, syntax));
                    }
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

    pub(super) fn services(&mut self, value: Value<'a>, syntax: &'a Expr) -> Vec<Service<'a>> {
        match value {
            Value::Scope(scope) => vec![Service::Scope(scope.into_scope())],
            Value::Resource(resource) => vec![Service::Resource(resource.into_resource())],
            Value::Service(service) => vec![Rc::unwrap_or_clone(service)],
            Value::SwaggerUi(services) => services,
            Value::List(values) => {
                let mut services = Vec::new();
                for (presence, value) in values.iter() {
                    let mut members = self.services(value.clone(), syntax);
                    if presence == Presence::Conditional {
                        members.iter_mut().for_each(Registered::make_conditional);
                    }
                    services.extend(members);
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
                    let index = self.sources.functions;
                    let is_rewritten = functions
                        .iter()
                        .any(|function| can_be_rewritten(index.functions[*function].attributes));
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

    fn default_services(
        &mut self,
        argument: &Argument<'a>,
        span: &SourceSpan,
    ) -> Vec<DefaultService> {
        let (values, presence) = match &argument.value {
            Value::OneOf(values) => (values.as_slice(), Presence::Conditional),
            value => (std::slice::from_ref(value), argument.presence),
        };
        let handler = |value: &Value<'a>| match value {
            Value::Route(route) => route.handler.clone(),
            Value::Resource(resource) => {
                let resource = resource.clone().into_resource();
                resource.routes().iter().find_map(|entry| match entry {
                    RouteEntry::Route(route) => route.handler.clone(),
                    RouteEntry::Unresolved(_) => None,
                })
            }
            _ => None,
        };
        values
            .iter()
            .map(|value| DefaultService {
                span: span.clone(),
                presence,
                handler: handler(value).unwrap_or_else(|| Handler {
                    name: source_text(argument.syntax),
                    functions: Vec::new(),
                }),
            })
            .collect()
    }

    fn method_guard(&self, argument: Option<Argument<'a>>) -> Guards {
        let path = match argument.map(|argument| ungrouped_expression(argument.syntax)) {
            Some(Expr::Path(path)) if path.qself.is_none() => &path.path,
            _ => return Guards::custom(),
        };
        self.sources
            .external(self.current(), path, Namespace::Value, method_of_constant)
            .map_or_else(Guards::custom, Guards::method)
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
                for path in called.0 {
                    let functions = self.sources.resolve(closure.function, path);
                    for function in functions.unwrap_or_default() {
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
    let certain = argument.filter(|argument| argument.presence == Presence::Always);
    match certain.map(|argument| argument.value) {
        Some(Value::Guard(guards)) => guards,
        _ => Guards::custom(),
    }
}

fn only(arguments: Vec<Argument<'_>>) -> Option<Argument<'_>> {
    one_for_each_parameter(arguments).into_iter().next()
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
