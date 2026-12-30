use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, Token};

use crate::model::SourceSpan;
use crate::route_index::route_path_literal;

use super::super::body::{Method, Policy};
use super::super::deadline::{closure_coverage, function_coverage};
use super::super::functions::{path_start, CallTarget};
use super::super::known_calls::{
    describe, keeps_receiver, known_call, last_segment, registers_method, segments, KnownCall,
};
use super::super::value::{
    cover_routes, join_routes, wrap, Coverage, HandlerUse, Join, Layer, Route, Service, Value,
};
use super::super::wait::handler_wait;
use super::Evaluator;

impl Evaluator<'_> {
    pub(super) fn call(&mut self, call: &ExprCall) -> Value {
        let Expr::Path(function) = call.func.as_ref() else {
            self.visit_expr(&call.func);
            let args = self.arguments(&call.args);
            return self.hand_over(args, "a call");
        };
        let caller = self.function();
        let path = self.index.canonical_path(caller, &function.path);
        let target = self.call_target(&function.path);
        if matches!(target, CallTarget::Ambiguous) && self.exposure.tracks_clients() {
            let args = self.arguments(&call.args);
            self.indirect_call(&function.path);
            return self.hand_over(args, "an ambiguous call");
        }
        let known = known_call(&path);
        if let CallTarget::Local(id) = target {
            let mut args = self.arguments(&call.args);
            if self.index.functions[id].signature.receiver().is_some() && !args.is_empty() {
                args.remove(0);
            }
            return match self.invoke(id, args) {
                Value::Opaque if known == Some(KnownCall::Constructor) => Value::Component(Layer {
                    timeout: Coverage::Missing,
                    body: Policy::constructor(&path),
                }),
                value => value,
            };
        }

        let mut args = match known {
            Some(KnownCall::MiddlewareFn | KnownCall::MethodRouter) => Vec::new(),
            _ => self.arguments(&call.args),
        };
        match known {
            Some(KnownCall::Router) => Value::Service(Service {
                package: caller.file.package.clone(),
                span: self.span(function.span()),
                routes: Vec::new(),
                handed_over: false,
            }),
            Some(KnownCall::Serve) => {
                for arg in args {
                    self.expose(arg);
                }
                Value::Opaque
            }
            Some(KnownCall::Drop) => Value::Opaque,
            Some(KnownCall::Wrapper) if args.len() == 1 => args.remove(0),
            Some(KnownCall::OptionalLayer) => {
                let mut layer = self.layer(&args, &call.args);
                layer.body = layer.body.join(Policy::INHERITED);
                Value::Component(layer)
            }
            Some(KnownCall::TimeoutLayer) => Value::Component(Layer::timeout(Coverage::Covered)),
            Some(KnownCall::TimeoutService) => {
                if args.is_empty() {
                    return Value::Opaque;
                }
                wrap(args.remove(0), &Layer::timeout(Coverage::Covered))
            }
            Some(KnownCall::ServiceBuilder) => Value::Builder(Layer::timeout(Coverage::Missing)),
            Some(KnownCall::EmptyMethodRouter) => Value::MethodRouter(Vec::new()),
            Some(KnownCall::MiddlewareFn) => {
                self.visit_client_arguments(&call.args);
                self.middleware(call.args.last())
            }
            Some(KnownCall::MethodRouter) => {
                if self.exposure.tracks_clients()
                    && matches!(path.as_slice(), [root, _, ..] if root != "axum")
                {
                    let args = self.arguments(&call.args);
                    return self.hand_over(args, "an unknown method router");
                }
                Value::MethodRouter(self.handler_routes(
                    path.last().cloned().unwrap_or_default(),
                    function.span(),
                    &call.args,
                ))
            }
            Some(KnownCall::Constructor) if !args.iter().any(Value::holds_service) => {
                if matches!(target, CallTarget::Ambiguous) {
                    self.indirect_call(&function.path);
                }
                self.unresolved_method(last_segment(&function.path));
                Value::Component(Layer {
                    timeout: Coverage::Missing,
                    body: Policy::constructor(&path),
                })
            }
            Some(KnownCall::Constructor | KnownCall::Wrapper) | None => {
                if matches!(target, CallTarget::Ambiguous) {
                    self.indirect_call(&function.path);
                }
                self.hand_over(args, &format!("`{}`", segments(&function.path).join("::")))
            }
        }
    }

    fn call_target(&self, path: &syn::Path) -> CallTarget {
        if !self.exposure.tracks_clients() {
            return self.index.target(self.function(), path);
        }
        if path.get_ident().is_some_and(|name| {
            let name = name.unraw();
            self.frame
                .scope
                .iter()
                .any(|(binding, _)| name == binding.trim_start_matches("r#"))
        }) {
            return CallTarget::Ambiguous;
        }
        self.index.client_target(self.function(), path)
    }

    fn arguments(&mut self, args: &Punctuated<Expr, Token![,]>) -> Vec<Value> {
        args.iter().map(|arg| self.eval(arg)).collect()
    }

    fn visit_client_arguments(&mut self, args: &Punctuated<Expr, Token![,]>) {
        if self.exposure.tracks_clients() {
            for arg in args {
                self.visit_expr(arg);
            }
        }
    }

    fn middleware(&self, function: Option<&Expr>) -> Value {
        let coverage = match function {
            Some(Expr::Closure(closure)) => closure_coverage(self.index, self.function(), closure),
            Some(Expr::Path(path)) => match self.call_target(&path.path).local() {
                Some(id) => function_coverage(self.index, id),
                None => Coverage::Unresolved(format!("`{}`", segments(&path.path).join("::"))),
            },
            _ => Coverage::Unresolved("a middleware function".to_owned()),
        };
        Value::Component(Layer::timeout(coverage))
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

    fn method(&mut self, receiver: Value, call: &ExprMethodCall) -> Value {
        let name = call.method.to_string();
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
                    timeout: Coverage::Covered,
                    ..stack
                }),
                "request_body_limit" => Value::Builder(Layer {
                    body: Policy::CAPPED,
                    ..stack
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
                _ => {
                    self.visit_client_arguments(&call.args);
                    Value::Builder(stack)
                }
            },
            Value::MethodRouter(methods) => self.method_router_method(methods, name, call),
            Value::Component(component) => {
                self.unresolved_method(name.clone());
                let mut args = self.arguments(&call.args);
                if name == "layer" && args.first().is_some_and(Value::holds_service) {
                    return wrap(args.remove(0), &component);
                }
                if name == "layer" || name == "route_layer" {
                    let layer = self.layer(&args, &call.args);
                    return Value::Component(layer.outside(component));
                }
                if args.iter().any(Value::holds_service) {
                    return self.hand_over(args, &format!("`.{name}(..)`"));
                }
                Value::Component(component)
            }
            Value::Opaque | Value::Moved | Value::Tuple(_) => {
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
                let layer = self.layer(&args, &call.args);
                cover_routes(&mut methods, &layer);
            }
            "merge" => match args.pop() {
                Some(Value::MethodRouter(other)) => {
                    join_routes(&mut methods, other, Join::Exposures);
                }
                other => methods.push(self.unresolved_route(
                    name,
                    call.method.span(),
                    other.as_ref(),
                    "unresolved method router",
                )),
            },
            _ if self.exposure.tracks_clients() => {
                args.push(Value::MethodRouter(methods));
                return self.hand_over(args, &format!("`.{name}(..)`"));
            }
            _ => {}
        }
        Value::MethodRouter(methods)
    }

    fn opaque_method(&mut self, receiver: Value, name: &str, call: &ExprMethodCall) -> Value {
        self.unresolved_method(name.to_owned());
        if matches!(name, "map" | "then" | "and_then") {
            if let Some(Expr::Closure(closure)) = call.args.first() {
                self.expose(receiver);
                return self.closure(closure);
            }
        }
        let mut args = self.arguments(&call.args);
        match name {
            "serve" => {
                for arg in args {
                    self.expose(arg);
                }
                Value::Opaque
            }
            "then_some" if args.len() == 1 => args.remove(0),
            "layer" if !args.iter().any(Value::holds_service) => {
                match self.argument_coverage(&args, &call.args) {
                    Coverage::Missing => Value::Opaque,
                    timeout => Value::Component(Layer {
                        timeout,
                        body: Policy::UNKNOWN,
                    }),
                }
            }
            _ => {
                args.push(receiver);
                self.hand_over(args, &format!("`.{name}(..)`"))
            }
        }
    }

    fn service_method(&mut self, mut service: Service, name: &str, call: &ExprMethodCall) -> Value {
        match name {
            "layer" | "route_layer" => {
                let layer = self.layer_argument(call);
                cover_routes(&mut service.routes, &layer);
            }
            "route" | "route_service" | "nest" | "nest_service" | "merge" | "routes" => {
                let label = call
                    .args
                    .first()
                    .and_then(route_path_literal)
                    .or_else(|| call.args.first().and_then(describe))
                    .unwrap_or_else(|| format!(".{name}(..)"));
                let arg = self.arguments(&call.args).pop().unwrap_or(Value::Opaque);
                match arg {
                    Value::Service(child) => {
                        join_routes(&mut service.routes, child.routes, Join::Exposures)
                    }
                    Value::MethodRouter(methods) => {
                        let span = self.span(call.method.span());
                        for mut route in methods {
                            route.label.clone_from(&label);
                            route.span.clone_from(&span);
                            service.routes.push(route);
                        }
                    }
                    _ => service.routes.push(self.unresolved_route(
                        label,
                        call.method.span(),
                        Some(&arg),
                        "unresolved route service",
                    )),
                }
            }
            _ if name.starts_with("typed_") => {
                for mut route in self.handler_routes(
                    name.trim_start_matches("typed_").to_owned(),
                    call.method.span(),
                    &call.args,
                ) {
                    route.label = format!(".{name}(..)");
                    service.routes.push(route);
                }
            }
            _ => {
                let mut values = self.arguments(&call.args);
                values.push(Value::Service(service));
                return self.hand_over(values, &format!("`.{name}(..)`"));
            }
        }
        Value::Service(service)
    }

    fn layer_argument(&mut self, call: &ExprMethodCall) -> Layer {
        let args = self.arguments(&call.args);
        self.layer(&args, &call.args)
    }

    fn layer(&self, values: &[Value], args: &Punctuated<Expr, Token![,]>) -> Layer {
        Layer {
            timeout: self.argument_coverage(values, args),
            body: values.last().map_or(Policy::UNKNOWN, Value::body_policy),
        }
    }

    fn argument_coverage(&self, values: &[Value], args: &Punctuated<Expr, Token![,]>) -> Coverage {
        values
            .last()
            .and_then(Value::coverage)
            .unwrap_or_else(|| self.unknown_argument(args))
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
        let mut layers = Layer::timeout(Coverage::Missing);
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
        if self.exposure.tracks_clients() {
            if let Value::MethodRouter(mut routes) | Value::Service(Service { mut routes, .. }) =
                value
            {
                cover_routes(&mut routes, &layers);
                return routes;
            }
        }
        if let Value::Component(_) | Value::MethodRouter(_) = value {
            layers.body = layers.body.outside(value.body_policy());
        }
        if let Some(coverage) = value.coverage() {
            layers.timeout = layers.timeout.max(coverage);
        }
        vec![self.registration(name, span, handler, layers)]
    }

    pub(super) fn routes_macro(&self, item: &syn::Macro) -> Value {
        if self.exposure.tracks_clients() {
            let path = self.index.canonical_path(self.function(), &item.path);
            if path != ["routes"] && path != ["utoipa_axum", "routes"] {
                return Value::Opaque;
            }
        }
        let Ok(args) = item.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else {
            return Value::Opaque;
        };
        Value::MethodRouter(
            args.iter()
                .map(|arg| {
                    self.registration(
                        "routes".into(),
                        arg.span(),
                        Some(arg),
                        Layer::timeout(Coverage::Missing),
                    )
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
        let handler = handler.filter(|_| !name.ends_with("_service"));
        let shadowed = |name: &str| self.frame.scope.iter().any(|(binding, _)| binding == name);
        let wait = handler
            .and_then(|expr| handler_wait(self.index, self.function(), expr, &name, shadowed));
        let site = handler.and_then(|expr| {
            let Expr::Path(path) = expr else { return None };
            if !self.exposure.tracks_clients() {
                return None;
            }
            Some(HandlerUse {
                caller: self.frame.function,
                position: path_start(&path.path),
                handler: self.call_target(&path.path).local()?,
            })
        });
        Route {
            label: name,
            handler: site,
            factories: Default::default(),
            registration: (self.frame.function, span.start()),
            span: self.span(span),
            wait,
            coverage: layers.timeout,
            methods: vec![method],
        }
    }

    fn unresolved_route(
        &self,
        label: String,
        span: Span,
        value: Option<&Value>,
        reason: &str,
    ) -> Route {
        Route {
            label,
            handler: None,
            factories: Default::default(),
            registration: (self.frame.function, span.start()),
            span: self.span(span),
            wait: None,
            coverage: Coverage::Missing,
            methods: vec![Method::unresolved(
                reason,
                value.map_or(Policy::UNKNOWN, Value::body_policy),
            )],
        }
    }

    fn unknown_argument(&self, args: &Punctuated<Expr, Token![,]>) -> Coverage {
        let Some(arg) = args.last() else {
            return Coverage::Unresolved("a missing argument".to_owned());
        };
        let start = self.span(arg.span());
        Coverage::Unresolved(match describe(arg) {
            Some(name) => format!("`{name}`"),
            None => format!("the value at {}:{}", start.file, start.line),
        })
    }

    fn span(&self, span: Span) -> SourceSpan {
        let start = span.start();
        self.function()
            .file
            .span_at(start.line.max(1), start.column + 1)
    }
}

fn is_self(expr: &Expr) -> bool {
    matches!(expr, Expr::Path(path) if path.path.is_ident("self"))
}
