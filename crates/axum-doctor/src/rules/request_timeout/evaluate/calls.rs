use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, Token};

use crate::model::SourceSpan;
use crate::route_index::route_path_literal;

use super::super::deadline::{closure_coverage, function_coverage};
use super::super::known_calls::{
    describe, keeps_receiver, known_call, last_segment, registers_method, segments, KnownCall,
};
use super::super::value::{
    cover_routes, handed_over, join_routes, wrap, Coverage, Route, Service, Value,
};
use super::super::wait::handler_wait;
use super::Evaluator;

impl Evaluator<'_> {
    pub(super) fn call(&mut self, call: &ExprCall) -> Value {
        let Expr::Path(function) = call.func.as_ref() else {
            self.visit_expr(&call.func);
            return handed_over(self.arguments(&call.args), "a call");
        };
        let caller = self.function();
        let path = self.index.canonical_path(caller, &function.path);
        let known = known_call(&path);
        if let Some(id) = self.index.resolve(caller, &function.path) {
            let mut args = self.arguments(&call.args);
            if self.index.functions[id].signature.receiver().is_some() && !args.is_empty() {
                args.remove(0);
            }
            return match self.invoke(id, args) {
                Value::Opaque if known == Some(KnownCall::Constructor) => {
                    Value::Component(Coverage::Missing)
                }
                value => value,
            };
        }

        if known == Some(KnownCall::MiddlewareFn) {
            return self.middleware(call.args.last());
        }
        let mut args = self.arguments(&call.args);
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
                Value::Component(self.argument_coverage(&args, &call.args))
            }
            Some(KnownCall::TimeoutLayer) => Value::Component(Coverage::Covered),
            Some(KnownCall::TimeoutService) => {
                if args.is_empty() {
                    return Value::Opaque;
                }
                wrap(args.remove(0), &Coverage::Covered)
            }
            Some(KnownCall::ServiceBuilder) => Value::Builder(Coverage::Missing),
            Some(KnownCall::EmptyMethodRouter) => Value::MethodRouter(Vec::new()),
            Some(KnownCall::MethodRouter) => Value::MethodRouter(
                self.registration(
                    path.last().cloned().unwrap_or_default(),
                    function.span(),
                    &args,
                    &call.args,
                )
                .into_iter()
                .collect(),
            ),
            Some(KnownCall::Constructor) if !args.iter().any(Value::holds_service) => {
                self.indirect_call(&function.path);
                self.unresolved_method(last_segment(&function.path));
                Value::Component(Coverage::Missing)
            }
            Some(KnownCall::Constructor | KnownCall::Wrapper | KnownCall::MiddlewareFn) | None => {
                self.indirect_call(&function.path);
                handed_over(args, &format!("`{}`", segments(&function.path).join("::")))
            }
        }
    }

    fn arguments(&mut self, args: &Punctuated<Expr, Token![,]>) -> Vec<Value> {
        args.iter().map(|arg| self.eval(arg)).collect()
    }

    fn middleware(&self, function: Option<&Expr>) -> Value {
        let coverage = match function {
            Some(Expr::Closure(closure)) => closure_coverage(self.index, self.function(), closure),
            Some(Expr::Path(path)) => match self.index.resolve(self.function(), &path.path) {
                Some(id) => function_coverage(self.index, id),
                None => Coverage::Unresolved(format!("`{}`", segments(&path.path).join("::"))),
            },
            _ => Coverage::Unresolved("a middleware function".to_owned()),
        };
        Value::Component(coverage)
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
            Some(value) if cloned => value,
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
            Value::Builder(coverage) => match name.as_str() {
                "timeout" => Value::Builder(Coverage::Covered),
                "layer" | "option_layer" | "layer_fn" => {
                    Value::Builder(coverage.max(self.layer_argument(call)))
                }
                "service" => match self.arguments(&call.args).pop() {
                    Some(inner) if inner.holds_service() => wrap(inner, &coverage),
                    inner => Value::Component(
                        coverage.max(self.argument_coverage(inner.as_slice(), &call.args)),
                    ),
                },
                _ => Value::Builder(coverage),
            },
            Value::MethodRouter(methods) => self.method_router_method(methods, name, call),
            Value::Component(coverage) => {
                self.unresolved_method(name.clone());
                let mut args = self.arguments(&call.args);
                if name == "layer" && args.first().is_some_and(Value::holds_service) {
                    return wrap(args.remove(0), &coverage);
                }
                if name == "layer" || name == "route_layer" {
                    let layer = self.argument_coverage(&args, &call.args);
                    return Value::Component(coverage.max(layer));
                }
                if args.iter().any(Value::holds_service) {
                    return handed_over(args, &format!("`.{name}(..)`"));
                }
                Value::Component(coverage)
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
        let mut args = self.arguments(&call.args);
        match name.as_str() {
            "layer" | "route_layer" => {
                let layer = self.argument_coverage(&args, &call.args);
                cover_routes(&mut methods, &layer);
            }
            "merge" => {
                if let Some(Value::MethodRouter(other)) = args.pop() {
                    join_routes(&mut methods, other, Coverage::min);
                }
            }
            _ if registers_method(&name) => {
                methods.extend(self.registration(name, call.method.span(), &args, &call.args))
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
                    coverage => Value::Component(coverage),
                }
            }
            _ => {
                args.push(receiver);
                handed_over(args, &format!("`.{name}(..)`"))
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
                        join_routes(&mut service.routes, child.routes, Coverage::min)
                    }
                    Value::MethodRouter(methods) => {
                        let span = self.span(call.method.span());
                        for mut route in methods {
                            route.label.clone_from(&label);
                            route.span.clone_from(&span);
                            service.routes.push(route);
                        }
                    }
                    _ => {}
                }
            }
            _ if name.starts_with("typed_") => {
                let handlers = self.arguments(&call.args);
                if let Some(mut route) = self.registration(
                    name.trim_start_matches("typed_").to_owned(),
                    call.method.span(),
                    &handlers,
                    &call.args,
                ) {
                    route.label = format!(".{name}(..)");
                    service.routes.push(route);
                }
            }
            _ => {
                let mut values = self.arguments(&call.args);
                values.push(Value::Service(service));
                return handed_over(values, &format!("`.{name}(..)`"));
            }
        }
        Value::Service(service)
    }

    fn layer_argument(&mut self, call: &ExprMethodCall) -> Coverage {
        let args = self.arguments(&call.args);
        self.argument_coverage(&args, &call.args)
    }

    fn argument_coverage(&self, values: &[Value], args: &Punctuated<Expr, Token![,]>) -> Coverage {
        values
            .last()
            .and_then(Value::coverage)
            .unwrap_or_else(|| self.unknown_argument(args))
    }

    fn registration(
        &self,
        method: String,
        span: Span,
        values: &[Value],
        args: &Punctuated<Expr, Token![,]>,
    ) -> Option<Route> {
        if method.ends_with("_service") {
            return None;
        }
        let verb = if method == "on"
            && matches!(args.first(), Some(Expr::Path(filter)) if last_segment(&filter.path) == "GET")
        {
            "get"
        } else {
            &method
        };
        let coverage = values
            .last()
            .and_then(Value::coverage)
            .unwrap_or(Coverage::Missing);
        self.handler_route(verb, span, args.last()?, coverage)
    }

    pub(super) fn routes_macro(&self, item: &syn::Macro) -> Value {
        let Ok(args) = item.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else {
            return Value::Opaque;
        };
        Value::MethodRouter(
            args.iter()
                .filter_map(|arg| self.handler_route("routes", arg.span(), arg, Coverage::Missing))
                .collect(),
        )
    }

    fn handler_route(
        &self,
        method: &str,
        span: Span,
        handler: &Expr,
        coverage: Coverage,
    ) -> Option<Route> {
        let wait = handler_wait(self.index, self.function(), handler, method, |name| {
            self.frame.scope.iter().any(|(binding, _)| binding == name)
        })?;
        Some(Route {
            label: method.to_owned(),
            factories: Default::default(),
            registration: (self.frame.function, span.start()),
            span: self.span(span),
            wait,
            coverage,
        })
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
