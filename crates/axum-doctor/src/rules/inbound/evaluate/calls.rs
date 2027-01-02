use std::collections::BTreeSet;

use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, Token};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::CallTarget;
use web_doctor_engine::resolution::{last_segment, segments};
use web_doctor_engine::source_index::call_span;

use crate::route_index::{join_paths, route_path_literal};

use super::super::body::{Method, Policy};
use super::super::early_response::{closure_order, function_order};
use super::super::known_calls::{
    describe, keeps_receiver, known_call, registers_method, KnownCall,
};
use super::super::order::{may_set_cors, MethodFallback, Order, Placement, TIMEOUT};
use super::super::served::ServeCall;
use super::super::value::{
    cover_routes, handed_over, join_routes, set_method_fallback, wrap, Join, Layer, Route, Service,
    Task, Value,
};
use super::Evaluator;

impl Evaluator<'_> {
    pub(super) fn call(&mut self, call: &ExprCall) -> Value {
        let Expr::Path(function) = call.func.as_ref() else {
            self.visit_expr(&call.func);
            let args = self.arguments(&call.args);
            return handed_over(args);
        };
        let caller = self.function();
        let path = self.index.canonical_path(caller, &function.path);
        let target = self.index.target(caller, &function.path);
        let known = known_call(&path);
        if let CallTarget::Local(id) = target {
            let mut args = self.arguments(&call.args);
            if self.index.functions[id].signature.receiver().is_some() && !args.is_empty() {
                args.remove(0);
            }
            return match self.invoke(id, args) {
                Value::Opaque if known == Some(KnownCall::Constructor) => {
                    self.constructed(&path, call)
                }
                value => value,
            };
        }

        let name = last_segment(&function.path);
        let mut args = match known {
            Some(KnownCall::MiddlewareFn | KnownCall::MapFn | KnownCall::MethodRouter) => {
                Vec::new()
            }
            _ => self.call_arguments(&name, &call.args),
        };
        match known {
            Some(KnownCall::Router) => Value::Service(Service {
                package: caller.file.package.clone(),
                span: self.span(function.span()),
                routes: Vec::new(),
                handed_over: false,
                all_routes_known: true,
                rewritten_uri_matters: false,
                method_fallback: None,
            }),
            Some(KnownCall::Serve) => {
                let server = self.serve(call_span(call), &args);
                for arg in args {
                    self.expose(arg);
                }
                server
            }
            Some(KnownCall::Drop) => Value::Opaque,
            Some(KnownCall::Wrapper) if args.len() == 1 => args.remove(0),
            Some(KnownCall::OptionalLayer) => {
                let mut layer = self.layer(&args, &call.args);
                layer.body = layer.body.join(Policy::INHERITED);
                Value::Component(layer)
            }
            Some(KnownCall::ServiceBuilder) => Value::Builder(Layer::default()),
            Some(KnownCall::EmptyMethodRouter) => Value::MethodRouter(Vec::new()),
            Some(KnownCall::MiddlewareFn) => Value::Component(Layer {
                order: self.middleware_order(call.args.last()),
                ..Layer::default()
            }),
            Some(KnownCall::MapFn) => Value::Component(Layer {
                body: Policy::UNKNOWN,
                order: self.middleware_order(call.args.last()),
            }),
            Some(KnownCall::MethodRouter) => Value::MethodRouter(self.handler_routes(
                path.last().cloned().unwrap_or_default(),
                function.span(),
                &call.args,
            )),
            Some(KnownCall::Constructor) if path.iter().any(|name| name == "UnixListener") => {
                Value::UnixListener
            }
            Some(KnownCall::Constructor) if !args.iter().any(is_handed_over) => {
                if matches!(target, CallTarget::Ambiguous) {
                    self.indirect_call(&function.path);
                }
                self.unresolved_method(last_segment(&function.path));
                self.constructed(&path, call)
            }
            Some(KnownCall::Constructor | KnownCall::Wrapper) | None => {
                if matches!(target, CallTarget::Ambiguous) {
                    self.indirect_call(&function.path);
                }
                let value = handed_over(args);
                self.driven(&name, value)
            }
        }
    }

    fn constructed(&self, path: &[String], call: &ExprCall) -> Value {
        Value::Component(Layer {
            body: Policy::constructor(path),
            order: Order::constructor(path, call.args.first(), || self.span(call.func.span())),
        })
    }

    pub(super) fn struct_literal(&mut self, value: &syn::ExprStruct) -> Value {
        syn::visit::visit_expr_struct(self, value);
        let path = self.index.canonical_path(self.function(), &value.path);
        if path.last().is_some_and(|name| name == "GovernorLayer") {
            Value::Component(Layer {
                order: Order::constructor(&path, None, || self.span(value.span())),
                ..Layer::default()
            })
        } else {
            Value::Opaque
        }
    }

    fn call_arguments(&mut self, name: &str, args: &Punctuated<Expr, Token![,]>) -> Vec<Value> {
        if !name.starts_with("spawn") {
            return self.arguments(args);
        }
        let (args, _) = self.unpolled(|evaluator| evaluator.arguments(args));
        args.into_iter()
            .map(|arg| match arg {
                Value::Future { .. } => Value::Opaque,
                arg => arg,
            })
            .collect()
    }

    fn driven(&mut self, name: &str, value: Value) -> Value {
        if name == "block_on" {
            self.awaited(value)
        } else {
            value
        }
    }

    fn arguments(&mut self, args: &Punctuated<Expr, Token![,]>) -> Vec<Value> {
        args.iter().map(|arg| self.eval(arg)).collect()
    }

    fn middleware_order(&self, function: Option<&Expr>) -> Order {
        match function {
            Some(Expr::Closure(closure)) => {
                let span = self.span(closure.span());
                closure_order(self.index, self.function(), closure, span)
            }
            Some(Expr::Path(path)) => match self.index.resolve(self.function(), &path.path) {
                Some(id) => function_order(self.index, id, self.span(path.span())),
                None if may_set_cors(&segments(&path.path).join("::")) => Order::unconfirmed_cors(),
                None => Order::default(),
            },
            _ => Order::default(),
        }
    }

    fn serve(&mut self, span: Span, args: &[Value]) -> Value {
        let root = self.frame.entry_function;
        let start = self.active.iter().rposition(|id| *id == root);
        let service = args.iter().find_map(|arg| match arg {
            Value::Service(service) => Some(service.clone()),
            _ => None,
        });
        self.serve_calls.push(ServeCall {
            functions: self.active[start.unwrap_or_default()..].to_vec(),
            span: self.span(span),
            polled: false,
            unix_socket: args.contains(&Value::UnixListener),
            service,
        });
        Value::future(
            BTreeSet::from([Task::Serve(self.serve_calls.len() - 1)]),
            Value::Opaque,
        )
    }

    pub(super) fn method_chain(&mut self, expr: &Expr) -> Value {
        let mut calls = Vec::new();
        let mut receiver = expr;
        while let Expr::MethodCall(call) = receiver {
            calls.push(call);
            receiver = &call.receiver;
        }
        let cloned = calls
            .last()
            .is_some_and(|call| call.method == "clone" || call.method == "as_ref");
        let mut value = match self.peek(receiver) {
            Some(value) if cloned => value.clone(),
            _ if is_self(receiver) => match calls.pop().map(|call| self.own_method(call)) {
                Some(value) => value,
                None => Value::Opaque,
            },
            _ => self.eval(receiver),
        };
        for call in calls.into_iter().rev() {
            value = self.method(value, call);
            value = self.driven(&call.method.to_string(), value);
        }
        value
    }

    fn own_method(&mut self, call: &ExprMethodCall) -> Value {
        let caller = self.function();
        let name = call.method.to_string();
        let target = caller
            .owner
            .as_deref()
            .and_then(|owner| self.index.method(caller, owner, &name));
        match target {
            Some(id) => {
                let args = self.arguments(&call.args);
                self.invoke(id, args)
            }
            None => self.method(Value::Opaque, call),
        }
    }

    fn method(&mut self, mut receiver: Value, call: &ExprMethodCall) -> Value {
        let name = call.method.to_string();
        if let Value::Service(service) = &mut receiver {
            self.router_fallback(service, &name, call);
        }
        if let (Value::MethodRouter(methods), "fallback") = (&mut receiver, name.as_str()) {
            set_method_fallback(methods);
        }
        if keeps_receiver(&name) {
            for arg in &call.args {
                self.visit_expr(arg);
            }
            return receiver;
        }
        if name == "split_for_parts" {
            return Value::Tuple(vec![receiver, Value::Opaque]);
        }
        match receiver {
            Value::Service(service) => self.service_method(service, &name, call),
            Value::Builder(stack) => match name.as_str() {
                "timeout" => Value::Builder(Layer {
                    order: self.builder_rejection(stack.order, call, TIMEOUT),
                    ..stack
                }),
                "request_body_limit" => Value::Builder(Layer {
                    body: Policy::CAPPED,
                    order: self.builder_rejection(stack.order, call, "413"),
                }),
                "layer" | "option_layer" | "layer_fn" => {
                    let mut layer = self.layer_argument(call);
                    if name == "option_layer" {
                        layer.body = layer.body.join(Policy::INHERITED);
                    }
                    Value::Builder(stack.outside(layer))
                }
                "service" => match self.arguments(&call.args).pop() {
                    Some(inner) if inner.holds_service() => wrap(inner, &stack),
                    inner => {
                        Value::Component(stack.outside(self.layer(inner.as_slice(), &call.args)))
                    }
                },
                _ => Value::Builder(stack),
            },
            Value::MethodRouter(methods) => self.method_router_method(methods, name, call),
            Value::UnixListener => Value::Opaque,
            Value::Component(component) => {
                self.unresolved_method(name.clone());
                let tasks = self.calls_method(&name);
                let mut args = self.call_arguments(&name, &call.args);
                if name == "layer" && args.first().is_some_and(Value::holds_service) {
                    return wrap(args.remove(0), &component);
                }
                if name == "layer" || name == "route_layer" {
                    let layer = self.layer(&args, &call.args);
                    return Value::Component(layer.outside(component));
                }
                if !tasks.is_empty() {
                    args.push(Value::future(tasks, Value::Opaque));
                }
                if args.iter().any(is_handed_over) {
                    return handed_over(args);
                }
                Value::Component(component)
            }
            Value::Opaque | Value::Moved | Value::Future { .. } | Value::Tuple(_) => {
                self.opaque_method(receiver, &name, call)
            }
        }
    }

    fn method_router_method(
        &mut self,
        mut methods: Vec<Route>,
        name: String,
        call: &ExprMethodCall,
    ) -> Value {
        if registers_method(&name) {
            methods.extend(self.handler_routes(name, call.method.span(), &call.args));
            return Value::MethodRouter(methods);
        }
        let mut args = self.arguments(&call.args);
        match name.as_str() {
            "layer" | "route_layer" => {
                let mut layer = self.applied_layer(&args, call);
                layer.order = layer.order.on_one_route();
                cover_routes(&mut methods, &layer);
            }
            "merge" => match args.pop() {
                Some(Value::MethodRouter(other)) => {
                    join_routes(&mut methods, other, Join::Exposures);
                }
                other => {
                    methods.push(self.unresolved_route(name, call.method.span(), other.as_ref()))
                }
            },
            _ => {}
        }
        Value::MethodRouter(methods)
    }

    fn opaque_method(&mut self, receiver: Value, name: &str, call: &ExprMethodCall) -> Value {
        self.unresolved_method(name.to_owned());
        if matches!(name, "map" | "then" | "and_then") && !receiver.holds_future() {
            if let Some(Expr::Closure(closure)) = call.args.first() {
                self.expose(receiver);
                return self.closure(closure);
            }
        }
        let tasks = self.calls_method(name);
        let mut args = self.call_arguments(name, &call.args);
        match name {
            "serve" => {
                let server = if args.iter().any(|arg| matches!(arg, Value::Service(_))) {
                    self.serve(call.method.span(), &args)
                } else {
                    Value::Opaque
                };
                for arg in args {
                    self.expose(arg);
                }
                server.join(Value::future(tasks, Value::Opaque))
            }
            "then_some" if args.len() == 1 => args.remove(0),
            _ => {
                args.extend([receiver, Value::future(tasks, Value::Opaque)]);
                handed_over(args)
            }
        }
    }

    fn service_method(&mut self, mut service: Service, name: &str, call: &ExprMethodCall) -> Value {
        match name {
            "layer" | "route_layer" => {
                let layer = self.layer_argument(call);
                service.apply_layer(&layer, &self.span(call.method.span()));
            }
            "route" | "route_service" | "nest" | "nest_service" | "merge" | "routes" => {
                let label = call
                    .args
                    .first()
                    .and_then(route_path_literal)
                    .or_else(|| call.args.first().and_then(describe))
                    .unwrap_or_else(|| format!(".{name}(..)"));
                let path = call.args.first().and_then(route_path_literal);
                let arg = self.arguments(&call.args).pop().unwrap_or(Value::Opaque);
                service.rewritten_uri_matters |= name.ends_with("_service");
                match arg {
                    Value::Service(mut child) => {
                        if name.starts_with("nest") {
                            service.all_routes_known &= path.is_some();
                            for route in &mut child.routes {
                                route.path = path
                                    .as_ref()
                                    .zip(route.path.as_ref())
                                    .map(|(prefix, path)| join_paths(prefix, path));
                            }
                        }
                        for route in &mut child.routes {
                            service.mark_late_route(route);
                        }
                        service.add_child(child);
                    }
                    Value::MethodRouter(methods) => {
                        service.all_routes_known &= path.is_some();
                        let span = self.span(call.method.span());
                        let mut added = Vec::new();
                        for mut route in methods {
                            route.label.clone_from(&label);
                            route.path.clone_from(&path);
                            route.span.clone_from(&span);
                            service.rewritten_uri_matters |= route
                                .methods
                                .iter()
                                .any(|method| method.name.ends_with("_SERVICE"));
                            added.push(route);
                        }
                        for route in &mut added {
                            service.mark_late_route(route);
                        }
                        service.routes.append(&mut added);
                    }
                    _ => {
                        service.rewritten_uri_matters = true;
                        service.all_routes_known &= match name {
                            "route" | "route_service" => path.is_some(),
                            _ => matches!(arg, Value::Component(_)),
                        };
                        let mut route =
                            self.unresolved_route(label, call.method.span(), Some(&arg));
                        route.path = path;
                        service.routes.push(route);
                    }
                }
            }
            _ if name.starts_with("typed_") => {
                for mut route in self.handler_routes(
                    name.trim_start_matches("typed_").to_owned(),
                    call.method.span(),
                    &call.args,
                ) {
                    route.label = format!(".{name}(..)");
                    service.mark_late_route(&mut route);
                    service.routes.push(route);
                }
            }
            _ => {
                let mut values = self.arguments(&call.args);
                values.push(Value::Service(service));
                return handed_over(values);
            }
        }
        Value::Service(service)
    }

    fn layer_argument(&mut self, call: &ExprMethodCall) -> Layer {
        let args = self.arguments(&call.args);
        self.applied_layer(&args, call)
    }

    fn applied_layer(&self, args: &[Value], call: &ExprMethodCall) -> Layer {
        let mut layer = self.layer(args, &call.args);
        if !matches!(args.last(), Some(Value::Builder(_))) {
            layer.order = layer.order.applied_at(&self.span(call.method.span()));
        }
        layer
    }

    fn builder_rejection(
        &self,
        stack: Order,
        call: &ExprMethodCall,
        status: &'static str,
    ) -> Order {
        let name = format!("ServiceBuilder::{}", call.method);
        stack.outside(Order::rejecting(
            name,
            status,
            self.span(call.method.span()),
        ))
    }

    fn router_fallback(&self, service: &mut Service, name: &str, call: &ExprMethodCall) {
        match name {
            "fallback_service" => service.rewritten_uri_matters = true,
            "fallback" => service.rewritten_uri_matters |= self.may_read_uri(call.args.last()),
            "method_not_allowed_fallback" => {
                service.apply_method_fallback(self.span(call.method.span()));
            }
            _ => {}
        }
    }

    fn may_read_uri(&self, handler: Option<&Expr>) -> bool {
        match handler {
            Some(Expr::Closure(closure)) => !closure.inputs.is_empty(),
            Some(Expr::Path(path)) => self
                .index
                .resolve(self.function(), &path.path)
                .is_none_or(|id| !self.index.functions[id].signature.inputs.is_empty()),
            _ => true,
        }
    }

    fn layer(&self, values: &[Value], args: &Punctuated<Expr, Token![,]>) -> Layer {
        Layer {
            body: values.last().map_or(Policy::UNKNOWN, Value::body_policy),
            order: match values.last() {
                Some(Value::Opaque) | None
                    if args
                        .last()
                        .and_then(describe)
                        .is_some_and(|name| may_set_cors(&name)) =>
                {
                    Order::unconfirmed_cors()
                }
                Some(value) => value.order(),
                None => Order::default(),
            },
        }
    }

    fn handler_routes(
        &mut self,
        name: String,
        span: Span,
        args: &Punctuated<Expr, Token![,]>,
    ) -> Vec<Route> {
        let name = if name == "on"
            && matches!(args.first(), Some(Expr::Path(filter)) if last_segment(&filter.path) == "GET")
        {
            "get".to_owned()
        } else {
            name
        };
        let mut arguments = args.iter();
        let mut handler = arguments.next_back();
        for argument in arguments {
            self.eval(argument);
        }
        let mut layers = Layer::default();
        while let Some(Expr::MethodCall(call)) = handler {
            match call.method.to_string().as_str() {
                "layer" => layers = layers.outside(self.layer_argument(call)),
                "with_state" | "clone" => {
                    for arg in &call.args {
                        self.visit_expr(arg);
                    }
                }
                _ => break,
            }
            handler = Some(&call.receiver);
        }
        let value = match handler {
            Some(expr @ Expr::Path(_)) if self.peek(expr).is_some() => {
                handler = None;
                self.eval(expr)
            }
            Some(Expr::Path(_)) | None => Value::Opaque,
            Some(expr) => self.eval(expr),
        };
        if let Value::Component(_) | Value::MethodRouter(_) = value {
            layers.body = layers.body.outside(value.body_policy());
        }
        layers.order = layers.order.outside(value.order()).on_one_route();
        vec![self.registration(name, span, handler, layers)]
    }

    pub(super) fn routes_macro(&self, item: &syn::Macro) -> Value {
        let Ok(args) = item.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else {
            return Value::Opaque;
        };
        Value::MethodRouter(
            args.iter()
                .map(|arg| {
                    self.registration("routes".into(), arg.span(), Some(arg), Layer::default())
                })
                .collect(),
        )
    }

    fn registration(
        &self,
        name: String,
        span: Span,
        handler: Option<&Expr>,
        layers: Layer,
    ) -> Route {
        let method = Method::handler(self.index, self.function(), &name, handler, layers.body);
        let handler = handler
            .filter(|_| !name.ends_with("_service"))
            .map(handler_expr);
        let handler = handler.and_then(|expr| match expr {
            Expr::Path(path) => self.index.resolve(self.function(), &path.path),
            _ => None,
        });
        let method_fallback = if name.starts_with("any") {
            MethodFallback::Custom
        } else {
            MethodFallback::Default
        };
        Route {
            label: name,
            path: None,
            handler,
            factories: Default::default(),
            registration: (self.frame.function, span.start()),
            span: self.span(span),
            methods: vec![method],
            placements: vec![Placement::new(layers.order, method_fallback)],
        }
    }

    fn unresolved_route(&self, label: String, span: Span, value: Option<&Value>) -> Route {
        Route {
            label,
            path: None,
            handler: None,
            factories: Default::default(),
            registration: (self.frame.function, span.start()),
            span: self.span(span),
            methods: vec![Method::unresolved(
                value.map_or(Policy::UNKNOWN, Value::body_policy),
            )],
            placements: vec![Placement::new(Order::default(), MethodFallback::Custom)],
        }
    }

    fn span(&self, span: Span) -> SourceSpan {
        let start = span.start();
        self.function()
            .file
            .span_at(start.line.max(1), start.column + 1)
    }
}

fn is_handed_over(arg: &Value) -> bool {
    arg.holds_service() || arg.holds_future()
}

fn is_self(expr: &Expr) -> bool {
    matches!(expr, Expr::Path(path) if path.path.is_ident("self"))
}

fn handler_expr(mut handler: &Expr) -> &Expr {
    loop {
        handler = match handler {
            Expr::Group(expr) => &expr.expr,
            Expr::Paren(expr) => &expr.expr,
            Expr::MethodCall(call)
                if matches!(
                    call.method.to_string().as_str(),
                    "layer" | "with_state" | "clone"
                ) =>
            {
                &call.receiver
            }
            _ => return handler,
        };
    }
}
