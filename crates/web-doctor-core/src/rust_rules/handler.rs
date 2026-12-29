use std::ops::Range;

use proc_macro2::{LineColumn, Span};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprCall, Item, Stmt};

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
    Environment,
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
                remediation: "Construct database pools during application startup and inject shared state into handlers.",
            },
            Self::HttpClient => RuleMetadataSpec {
                id,
                title: "reqwest Client created inside handler",
                category: Category::HttpClient,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["http-client", "reqwest"],
                explanation: "Reports reqwest Client construction inside route handlers.",
                remediation: "Construct and reuse reqwest clients during application startup or shared state initialization.",
            },
            Self::Unwrap => RuleMetadataSpec {
                id,
                title: "unwrap/expect in handler",
                category: Category::Errors,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports unwrap or expect calls inside route handlers.",
                remediation: "Return structured errors from handlers instead of panicking on unwrap or expect.",
            },
            Self::Placeholder => RuleMetadataSpec {
                id,
                title: "todo/unimplemented in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports todo or unimplemented macros inside route handlers.",
                remediation: "Replace placeholders with implemented behavior before exposing the route.",
            },
            Self::Panic => RuleMetadataSpec {
                id,
                title: "panic in route handler",
                category: Category::Errors,
                severity: Severity::Error,
                confidence: Confidence::High,
                tags: &["errors"],
                explanation: "Reports panic calls inside route handlers.",
                remediation: "Return typed errors or fallback responses instead of panicking in request paths.",
            },
            Self::Environment => RuleMetadataSpec {
                id,
                title: "Environment variable read inside handler",
                category: Category::Config,
                severity: Severity::Warn,
                confidence: Confidence::High,
                tags: &["config"],
                explanation: "Reports environment variable reads inside route handlers.",
                remediation:
                    "Read environment configuration at startup and pass typed config into handlers.",
            },
        }
    }

    /// Reports each matching call in the selected handlers. Supply the exact
    /// `span().start()..span().end()` of each [`syn::ItemFn`] in `syntax`.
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
        visit_handlers(&syntax.items, names, handlers, &mut |function, names| {
            let handler = &function.sig.ident;
            if tests.contains(handler.span()) {
                return;
            }
            names.enter_generics(&function.sig.generics);
            for input in &function.sig.inputs {
                if let syn::FnArg::Typed(arg) = input {
                    names.bind(&arg.pat);
                }
            }
            let mut calls = HandlerCalls {
                rule: self,
                names,
                tests: &mut tests,
                matches: Vec::new(),
            };
            calls.visit_block(&function.block);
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
        });
        findings
    }
}

fn visit_handlers(
    items: &[Item],
    mut names: Names,
    handlers: &[Range<LineColumn>],
    check: &mut impl FnMut(&syn::ItemFn, &mut Names),
) {
    for item in items {
        match item {
            Item::Fn(function) => {
                let span = function.span();
                if handlers.contains(&(span.start()..span.end())) {
                    check(function, &mut names);
                }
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
            (HandlerRule::Environment, ["std", "env", "var" | "var_os"], 1)
            | (HandlerRule::Environment, ["std", "env", "vars" | "vars_os"], 0) => true,
            _ => false,
        };
        if matched {
            self.record(span, path.join("::"));
        }
    }

    fn check_method(&mut self, call: &syn::ExprMethodCall) {
        let method = call.method.to_string();
        match (self.rule, method.as_str(), call.args.len()) {
            (HandlerRule::Unwrap, "unwrap", 0) | (HandlerRule::Unwrap, "expect", 1) => {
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
            self.tests.visit_expr(arg);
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
            self.names.bind(&local.pat);
        }
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.names.enter_block([]);
        for pattern in &closure.inputs {
            self.names.bind(pattern);
        }
        self.visit_expr(&closure.body);
        self.names.leave();
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.names.enter_block([]);
        self.names.bind(&arm.pat);
        syn::visit::visit_arm(self, arm);
        self.names.leave();
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.visit_expr(&node.expr);
        self.names.enter_block([]);
        self.names.bind(&node.pat);
        self.visit_block(&node.body);
        self.names.leave();
    }

    fn visit_expr_let(&mut self, node: &'ast syn::ExprLet) {
        self.visit_expr(&node.expr);
        self.names.bind(&node.pat);
    }

    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        self.names.enter_block([]);
        self.visit_expr(&node.cond);
        self.visit_block(&node.then_branch);
        self.names.leave();
        if let Some((_, otherwise)) = &node.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.names.enter_block([]);
        syn::visit::visit_expr_while(self, node);
        self.names.leave();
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
            (
                HandlerRule::DatabasePool | HandlerRule::HttpClient | HandlerRule::Environment,
                Expr::Call(call),
            ) => self.check_call(call),
            (HandlerRule::DatabasePool | HandlerRule::Unwrap, Expr::MethodCall(call)) => {
                self.check_method(call)
            }
            (_, Expr::Macro(expr)) => self.check_macro(&expr.mac),
            _ => {}
        }
        syn::visit::visit_expr(self, expr);
    }

    fn visit_stmt_macro(&mut self, stmt: &'ast syn::StmtMacro) {
        self.check_macro(&stmt.mac);
    }
}

fn is_connect(method: &str) -> bool {
    matches!(
        method,
        "connect" | "connect_with" | "connect_lazy" | "connect_lazy_with"
    )
}
