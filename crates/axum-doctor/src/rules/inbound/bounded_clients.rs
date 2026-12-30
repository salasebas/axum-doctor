mod oauth;

use proc_macro2::LineColumn;
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, Ident, Pat, Stmt};

use crate::identifiers::identifiers;
use crate::model::{Diagnostic, ProjectSnapshot, Severity, SourceSpan};

use super::covered_handlers::covered_handlers;
use super::functions::{block_range, Function, FunctionIndex};

pub(in crate::rules) fn classify_clients(project: &ProjectSnapshot, findings: &mut [Diagnostic]) {
    let index = FunctionIndex::new(project);
    let mut handlers = None;
    for finding in findings {
        let (Some(package), Some(span)) = (&finding.package, &finding.span) else {
            continue;
        };
        let position = LineColumn {
            line: span.line,
            column: span.column - 1,
        };
        let mut candidates = index.functions.iter().filter(|function| {
            function.file.package == *package
                && function.file.relative_path == span.file
                && function.signature.asyncness.is_some()
                && function.owner.is_none()
                && block_range(function.block).contains(&position)
        });
        let Some(function) = candidates.next() else {
            continue;
        };
        if local_client(project, &index, function, span)
            && candidates.all(|other| {
                other.site() == function.site() && local_client(project, &index, other, span)
            })
            && handlers
                .get_or_insert_with(|| covered_handlers(project, &index))
                .contains(&function.site())
        {
            finding.severity = Severity::Info;
            finding.message = "Visible routes to this handler have request timeout middleware. This reqwest client has no total timeout of its own.".into();
        }
    }
}

fn local_client<'p>(
    project: &ProjectSnapshot,
    index: &FunctionIndex<'p>,
    function: &Function<'p>,
    span: &SourceSpan,
) -> bool {
    let mut statements = function.block.stmts.iter();
    while let Some(statement) = statements.next() {
        let Stmt::Local(local) = statement else {
            continue;
        };
        let Some(init) = &local.init else { continue };
        let (builder, adapter) = match init.expr.as_ref() {
            Expr::Call(call) if call.args.len() == 1 => (peel(&call.args[0]), Some(&call.func)),
            expr => (peel(expr), None),
        };
        let Expr::MethodCall(build) = builder else {
            continue;
        };
        let start = build.span().start();
        if build.method != "build" || start.line != span.line || start.column + 1 != span.column {
            continue;
        }
        let Some(name) = binding(&local.pat) else {
            return adapter.is_none() && matches!(local.pat, Pat::Wild(_));
        };
        let kind = match adapter {
            None => Client::Direct,
            Some(wrapper) if oauth::is_adapter(project, index, function, wrapper) => Client::OAuth,
            Some(_) => return false,
        };
        return confined(statements.as_slice(), name, kind);
    }
    false
}

fn binding(pat: &Pat) -> Option<&Ident> {
    match pat {
        Pat::Ident(binding) if binding.mutability.is_none() && binding.subpat.is_none() => {
            Some(&binding.ident)
        }
        Pat::Type(typed) => binding(&typed.pat),
        _ => None,
    }
}

fn peel(mut expr: &Expr) -> &Expr {
    loop {
        expr = match expr {
            Expr::Try(node) => &node.expr,
            Expr::Paren(node) => &node.expr,
            Expr::MethodCall(call)
                if matches!(
                    call.method.to_string().as_str(),
                    "map_err" | "unwrap" | "expect"
                ) =>
            {
                &call.receiver
            }
            _ => return expr,
        };
    }
}

#[derive(Clone, Copy)]
enum Client {
    Direct,
    OAuth,
    AdapterField,
}

impl Client {
    fn request(self, expr: &Expr) -> Option<&Expr> {
        let Expr::Await(wait) = peel(expr) else {
            return None;
        };
        let Expr::MethodCall(call) = wait.base.as_ref() else {
            return None;
        };
        match self {
            Self::OAuth if call.method == "request_async" && call.args.len() == 1 => {
                let Expr::Reference(arg) = &call.args[0] else {
                    return None;
                };
                Some(&arg.expr)
            }
            Self::AdapterField if call.method == "execute" => {
                let Expr::Field(field) = call.receiver.as_ref() else {
                    return None;
                };
                matches!(&field.member, syn::Member::Unnamed(i) if i.index == 0)
                    .then_some(&field.base)
            }
            Self::Direct if call.method == "execute" => Some(&call.receiver),
            Self::Direct if call.method == "send" => {
                let mut receiver = call.receiver.as_ref();
                while let Expr::MethodCall(method) = receiver {
                    match method.method.to_string().as_str() {
                        "get" | "post" | "put" | "patch" | "delete" | "head" | "request" => {
                            return Some(&method.receiver);
                        }
                        "header" | "headers" | "basic_auth" | "bearer_auth" | "body"
                        | "timeout" | "multipart" | "query" | "version" | "form" | "json" => {
                            receiver = &method.receiver;
                        }
                        _ => return None,
                    }
                }
                None
            }
            _ => None,
        }
    }
}

fn confined(statements: &[Stmt], name: &Ident, kind: Client) -> bool {
    let mut seen = false;
    for (i, statement) in statements.iter().enumerate() {
        match Uses::count(name, std::slice::from_ref(statement), Usage::Client) {
            0 => continue,
            1 => {}
            _ => return false,
        }
        let (expr, result) = match statement {
            Stmt::Local(local) => {
                let Some(init) = &local.init else {
                    return false;
                };
                (init.expr.as_ref(), Some(&local.pat))
            }
            Stmt::Expr(expr, semi) if semi.is_some() || body_receiver(peel(expr)).is_some() => {
                (expr, None)
            }
            _ => return false,
        };
        let body = body_receiver(peel(expr));
        if !matches!(kind.request(body.unwrap_or(expr)), Some(Expr::Path(path)) if refers_to(path, name))
        {
            return false;
        }
        seen = true;
        if body.is_some() || matches!(kind, Client::OAuth) {
            continue;
        }
        let Some(pat) = result else { continue };
        if matches!(pat, Pat::Wild(_)) {
            continue;
        }
        let Some(response) = binding(pat) else {
            return false;
        };
        if Uses::count(response, &statements[i + 1..], Usage::UnhandledResponse) != 0 {
            return false;
        }
    }
    seen || matches!(kind, Client::Direct)
}

fn body_receiver(expr: &Expr) -> Option<&Expr> {
    let Expr::Await(wait) = expr else { return None };
    let Expr::MethodCall(call) = wait.base.as_ref() else {
        return None;
    };
    (call.args.is_empty() && matches!(call.method.to_string().as_str(), "bytes" | "text" | "json"))
        .then_some(&call.receiver)
}

#[derive(Clone, Copy)]
enum Usage {
    Client,
    UnhandledResponse,
}

struct Uses<'a> {
    name: &'a Ident,
    references: usize,
    usage: Usage,
}

impl Uses<'_> {
    fn count(name: &Ident, statements: &[Stmt], usage: Usage) -> usize {
        let mut visitor = Uses {
            name,
            references: 0,
            usage,
        };
        for statement in statements {
            visitor.visit_stmt(statement);
        }
        visitor.references
    }
}

fn refers_to(path: &syn::ExprPath, name: &Ident) -> bool {
    path.path
        .get_ident()
        .is_some_and(|id| id == name || id.unraw() == name.unraw())
}

impl Visit<'_> for Uses<'_> {
    fn visit_expr_path(&mut self, path: &syn::ExprPath) {
        if refers_to(path, self.name) {
            self.references += 1;
        }
    }

    fn visit_macro(&mut self, mac: &syn::Macro) {
        if identifiers(mac.tokens.clone())
            .iter()
            .any(|id| self.name.unraw() == id.unraw())
        {
            self.references += 1;
        }
    }

    fn visit_expr(&mut self, expr: &Expr) {
        if matches!(self.usage, Usage::Client) {
            return visit::visit_expr(self, expr);
        }
        let receiver = match expr {
            Expr::MethodCall(call)
                if call.args.is_empty()
                    && matches!(
                        call.method.to_string().as_str(),
                        "status" | "version" | "headers"
                    ) =>
            {
                Some(call.receiver.as_ref())
            }
            Expr::Async(_) | Expr::Closure(_) => {
                self.usage = Usage::Client;
                visit::visit_expr(self, expr);
                self.usage = Usage::UnhandledResponse;
                return;
            }
            _ => body_receiver(expr),
        };
        if !matches!(receiver, Some(Expr::Path(path)) if refers_to(path, self.name)) {
            visit::visit_expr(self, expr);
        }
    }
}
