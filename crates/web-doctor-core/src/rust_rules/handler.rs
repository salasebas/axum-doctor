use std::ops::Range;

use proc_macro2::{LineColumn, Span};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, Expr, ExprCall, Item, Stmt};

use super::names::{sqlx_type, Names, SqlxType};
use super::test_context::TestCode;
use super::{macro_calls, Source};
use crate::{
    Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity, SourceSpan,
};

/// Checks for functions that the caller has identified as request handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandlerRule {
    DatabasePool,
    HttpClient,
    Unwrap,
    Placeholder,
    Panic,
}

impl HandlerRule {
    #[must_use]
    pub const fn spec(self, id: &'static str) -> RuleMetadataSpec {
        match self {
            Self::DatabasePool => RuleMetadataSpec {
                id,
                title: "Pool created inside handler",
                category: Category::Database,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["database", "sqlx"],
                explanation: "Reports database pool construction inside route handlers.",
                remediation: "Create the pool at startup and share it across handlers.",
            },
            Self::HttpClient => RuleMetadataSpec {
                id,
                title: "reqwest Client created inside handler",
                category: Category::HttpClient,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["http-client", "reqwest"],
                explanation: "Reports `reqwest` client or builder creation in route handlers.",
                remediation: "Create the reqwest client at startup and share it across handlers.",
            },
            Self::Unwrap => RuleMetadataSpec {
                id,
                title: "Awaited call unwrapped in handler",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports `unwrap` and `expect` on awaited calls that can fail while a handler runs.",
                remediation: "Handle the failure or return a structured error.",
            },
            Self::Placeholder => RuleMetadataSpec {
                id,
                title: "todo/unimplemented in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports todo or unimplemented macros inside route handlers.",
                remediation: "Implement the handler before exposing the route.",
            },
            Self::Panic => RuleMetadataSpec {
                id,
                title: "panic in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports panic calls inside route handlers.",
                remediation: "Return a typed error or a fallback response.",
            },
        }
    }

    /// Reports each matching call in the selected handlers. Supply the exact
    /// `span().start()..span().end()` of each [`syn::ItemFn`] or
    /// [`syn::ImplItemFn`] in `syntax`.
    #[must_use]
    pub fn check<M>(
        self,
        metadata: &RuleMetadata<M>,
        source: Source<'_>,
        syntax: &syn::File,
        handlers: &[Range<LineColumn>],
        message: &str,
        help: &str,
    ) -> Vec<Diagnostic> {
        if handlers.is_empty() {
            return Vec::new();
        }
        let mut tests = TestCode::find(syntax);
        let mut findings = Vec::new();
        let names = Names::module(&syntax.items);
        visit_handlers(
            &syntax.items,
            names,
            handlers,
            &mut |signature, block, names| {
                let handler = &signature.ident;
                if tests.contains(handler.span()) {
                    return;
                }
                names.enter_generics(&signature.generics);
                let mut calls = HandlerCalls {
                    rule: self,
                    names,
                    tests: &mut tests,
                    matches: Vec::new(),
                };
                calls.visit_block(block);
                calls.matches.sort_by_key(|(start, _)| *start);
                for (start, operation) in calls.matches {
                    let (line, column) = (start.line, start.column + 1);
                    findings.push(
                        metadata
                            .diagnostic_builder()
                            .package(source.package)
                            .span(SourceSpan::new(source.path, line, column))
                            .message(message)
                            .evidence("handler", format!("{handler} calls `{operation}`"))
                            .help(help)
                            .fingerprint(format!(
                                "{}:{}:{}:{handler}:{line}:{column}",
                                metadata.id, source.package, source.path
                            ))
                            .build(),
                    );
                }
                names.leave();
            },
        );
        findings
    }
}

fn visit_handlers(
    items: &[Item],
    mut names: Names,
    handlers: &[Range<LineColumn>],
    check: &mut impl FnMut(&syn::Signature, &syn::Block, &mut Names),
) {
    for item in items {
        match item {
            Item::Fn(function) => {
                if is_selected(function, &function.block, handlers) {
                    check(&function.sig, &function.block, &mut names);
                }
            }
            Item::Impl(item) => {
                names.enter_generics(&item.generics);
                for item in &item.items {
                    match item {
                        syn::ImplItem::Fn(method)
                            if is_selected(method, &method.block, handlers) =>
                        {
                            check(&method.sig, &method.block, &mut names);
                        }
                        _ => {}
                    }
                }
                names.leave();
            }
            Item::Macro(item) => names.declare_macro(item),
            Item::Mod(module) => {
                if let Some((_, items)) = &module.content {
                    visit_handlers(items, names.child_module(items), handlers, check);
                }
            }
            _ => {}
        }
    }
}

fn is_selected(function: &impl Spanned, body: &Block, handlers: &[Range<LineColumn>]) -> bool {
    let end = body.brace_token.span.close().end();
    handlers
        .iter()
        .any(|handler| handler.end == end && handler.start == function.span().start())
}

struct HandlerCalls<'a> {
    rule: HandlerRule,
    names: &'a mut Names,
    tests: &'a mut TestCode,
    matches: Vec<(LineColumn, String)>,
}

impl HandlerCalls<'_> {
    fn record(&mut self, span: Span, operation: String) {
        if !self.tests.contains(span) {
            self.matches.push((span.start(), operation));
        }
    }

    fn check_call(&mut self, call: &ExprCall) {
        let Some((path, span)) = self.names.resolve_call(call) else {
            return;
        };
        let parts = path.iter().map(String::as_str).collect::<Vec<_>>();
        let matched = match (self.rule, parts.as_slice(), call.args.len()) {
            (HandlerRule::DatabasePool, [module @ .., ty, method], 1) => {
                is_connect(method) && sqlx_type(module, ty) == Some(SqlxType::Pool)
            }
            (
                HandlerRule::HttpClient,
                ["reqwest", "Client", "new" | "builder" | "default"]
                | ["reqwest", "blocking", "Client", "new" | "builder" | "default"]
                | ["reqwest", "ClientBuilder", "new" | "default"]
                | ["reqwest", "blocking", "ClientBuilder", "new" | "default"],
                0,
            ) => true,
            _ => false,
        };
        if matched {
            self.record(span, path.join("::"));
        }
    }

    fn client_chain<'e>(&self, mut expr: &'e Expr) -> Option<Vec<&'e syn::ExprMethodCall>> {
        let mut settings = Vec::new();
        loop {
            match expr {
                Expr::MethodCall(call) => {
                    settings.push(call);
                    expr = &call.receiver;
                }
                Expr::Call(call) => {
                    let (path, _) = self.names.resolve_call(call)?;
                    return (path.first().is_some_and(|root| root == "reqwest"))
                        .then_some(settings);
                }
                _ => return None,
            }
        }
    }

    fn has_call_settings(&self, call: &syn::ExprMethodCall) -> bool {
        if call.method != "build" {
            return false;
        }
        self.client_chain(&call.receiver).is_some_and(|settings| {
            settings
                .iter()
                .flat_map(|setting| &setting.args)
                .any(uses_local_value)
        })
    }

    fn check_method(&mut self, call: &syn::ExprMethodCall) {
        let method = call.method.to_string();
        match (self.rule, method.as_str(), call.args.len()) {
            (HandlerRule::Unwrap, "unwrap", 0) | (HandlerRule::Unwrap, "expect", 1)
                if awaits_fallible_call(&call.receiver) =>
            {
                self.record(call.method.span(), format!(".{method}"));
            }
            (HandlerRule::DatabasePool, method, 1) if is_connect(method) => {
                if let Some(options) = self.pool_options(&call.receiver) {
                    self.record(call.method.span(), format!("{options}().{method}"));
                }
            }
            _ => {}
        }
    }

    fn pool_options(&self, mut receiver: &Expr) -> Option<String> {
        loop {
            match receiver {
                Expr::Paren(expr) => receiver = &expr.expr,
                Expr::MethodCall(call) => receiver = &call.receiver,
                Expr::Call(call) if call.args.is_empty() => {
                    let (path, _) = self.names.resolve_call(call)?;
                    let parts = path.iter().map(String::as_str).collect::<Vec<_>>();
                    let [module @ .., ty, "new" | "default"] = parts.as_slice() else {
                        return None;
                    };
                    return (sqlx_type(module, ty) == Some(SqlxType::PoolOptions))
                        .then(|| path.join("::"));
                }
                _ => return None,
            }
        }
    }

    fn check_macro(&mut self, invocation: &syn::Macro) {
        let path = &invocation.path;
        let Some(last) = path.segments.last() else {
            return;
        };
        let name = last.ident.to_string();
        let builtin = (path.segments.len() == 1 && !self.names.shadows_macro(&name))
            || (path.segments.len() == 2
                && (path.segments[0].ident == "std" || path.segments[0].ident == "core"));
        if builtin
            && matches!(
                (self.rule, name.as_str()),
                (HandlerRule::Placeholder, "todo" | "unimplemented")
                    | (HandlerRule::Panic, "panic")
            )
        {
            self.record(path.span(), format!("{name}!"));
        }
        self.names.enter_block([]);
        macro_calls::visit_arguments(invocation, |arg| {
            self.tests.add_expression(arg);
            self.visit_expr(arg);
        });
        self.names.leave();
    }
}

impl<'ast> Visit<'ast> for HandlerCalls<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        if let Item::Macro(item) = item {
            self.names.declare_macro(item);
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if !super::is_test_only(&local.attrs) {
            syn::visit::visit_local(self, local);
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.names
            .enter_block(block.stmts.iter().filter_map(|stmt| match stmt {
                Stmt::Item(item) => Some(item),
                _ => None,
            }));
        syn::visit::visit_block(self, block);
        self.names.leave();
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match (self.rule, expr) {
            (HandlerRule::DatabasePool | HandlerRule::HttpClient, Expr::Call(call)) => {
                self.check_call(call)
            }
            (HandlerRule::DatabasePool | HandlerRule::Unwrap, Expr::MethodCall(call)) => {
                self.check_method(call)
            }
            (HandlerRule::HttpClient, Expr::MethodCall(call)) => {
                match call.method.to_string().as_str() {
                    "get_or_init" | "get_or_try_init" => return self.visit_expr(&call.receiver),
                    "unwrap_or_else" | "unwrap_or" | "unwrap_or_default"
                        if self.client_chain(&call.receiver).is_some() =>
                    {
                        return self.visit_expr(&call.receiver);
                    }
                    _ => {}
                }
                if self.has_call_settings(call) {
                    return;
                }
            }
            (_, Expr::Macro(expr)) => self.check_macro(&expr.mac),
            _ => {}
        }
        if self.rule == HandlerRule::Unwrap && spawns_task(expr) {
            return;
        }
        syn::visit::visit_expr(self, expr);
    }

    fn visit_stmt_macro(&mut self, stmt: &'ast syn::StmtMacro) {
        self.check_macro(&stmt.mac);
    }
}

fn uses_local_value(expr: &Expr) -> bool {
    match expr {
        Expr::Path(path) => path
            .path
            .get_ident()
            .is_some_and(|name| name != "self" && name.to_string().starts_with(char::is_lowercase)),
        Expr::Reference(node) => uses_local_value(&node.expr),
        Expr::Unary(node) => uses_local_value(&node.expr),
        Expr::Field(node) => uses_local_value(&node.base),
        Expr::MethodCall(node) => uses_local_value(&node.receiver),
        Expr::Call(node) => node.args.iter().any(uses_local_value),
        _ => false,
    }
}

fn awaits_fallible_call(mut value: &Expr) -> bool {
    loop {
        match value {
            Expr::Paren(expr) => value = &expr.expr,
            Expr::MethodCall(call)
                if matches!(
                    call.method.to_string().as_str(),
                    "ok" | "map_err" | "context" | "with_context" | "wrap_err" | "wrap_err_with"
                ) =>
            {
                value = &call.receiver;
            }
            Expr::Await(expr) => return can_fail(&expr.base),
            _ => return false,
        }
    }
}

fn can_fail(future: &Expr) -> bool {
    match future {
        Expr::Paren(expr) => can_fail(&expr.expr),
        Expr::Call(_) => !spawns_task(future),
        Expr::MethodCall(call) => {
            let method = call.method.to_string();
            let locks = call.args.is_empty() && matches!(method.as_str(), "read" | "write");
            let is_exempt = matches!(
                method.as_str(),
                "lock"
                    | "lock_owned"
                    | "read_owned"
                    | "write_owned"
                    | "acquire"
                    | "acquire_owned"
                    | "acquire_many"
                    | "acquire_many_owned"
                    | "join_next"
                    | "oneshot"
            );
            !locks && !is_exempt && !spawns_task(future)
        }
        _ => false,
    }
}

fn spawns_task(call: &Expr) -> bool {
    let name = match call {
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Path(path) => path.path.segments.last().map(|name| &name.ident),
            _ => None,
        },
        Expr::MethodCall(call) => Some(&call.method),
        _ => None,
    };
    name.is_some_and(|name| {
        matches!(
            name.to_string().as_str(),
            "spawn" | "spawn_blocking" | "spawn_local" | "spawn_on" | "spawn_blocking_on"
        )
    })
}

fn is_connect(method: &str) -> bool {
    matches!(
        method,
        "connect" | "connect_with" | "connect_lazy" | "connect_lazy_with"
    )
}
