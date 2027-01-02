use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprMethodCall, Lit, Meta, Token};

use super::names::Names;
use super::test_context::TestCode;
use super::Source;
use crate::{
    Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity, SourceSpan,
};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Secret with a fallback in the source",
        category: Category::Security,
        severity: Severity::Error,
        confidence: Confidence::High,
        tags: &["security", "secrets"],
        explanation: "Reports environment secrets that fall back to a string in the source.",
        remediation: "Fail at startup when the variable is missing, or generate a random value.",
    }
}

/// Reports secrets read from the environment with a literal default, without showing the value.
#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    syntax: &syn::File,
) -> Vec<Diagnostic> {
    let mut search = Search {
        skipped: TestCode::with_debug_code(syntax),
        names: Names::module(&syntax.items),
        found: Vec::new(),
    };
    search.visit_file(syntax);
    search
        .found
        .into_iter()
        .map(|(variable, span)| {
            let start = span.start();
            let (line, column) = (start.line.max(1), start.column + 1);
            metadata
                .diagnostic_builder()
                .package(file.package)
                .span(SourceSpan::new(file.path, line, column))
                .message(format!(
                    "`{variable}` falls back to a value that anyone with the source can read."
                ))
                .evidence(super::IDENTIFIER, variable)
                .evidence("value_class", "string literal")
                .help(metadata.remediation)
                .fingerprint(format!(
                    "{}:{}:{}:{line}:{column}",
                    metadata.id, file.package, file.path
                ))
                .build()
        })
        .collect()
}

struct Search {
    skipped: TestCode,
    names: Names,
    found: Vec<(String, proc_macro2::Span)>,
}

impl Search {
    fn variable(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Paren(expr) => self.variable(&expr.expr),
            Expr::MethodCall(call)
                if matches!(
                    call.method.to_string().as_str(),
                    "ok" | "map_err" | "filter" | "as_deref" | "as_ref"
                ) =>
            {
                self.variable(&call.receiver)
            }
            Expr::Call(call) => {
                let (path, _) = self.names.resolve_call(call)?;
                (path == ["std", "env", "var"] || path == ["env", "var"]).then_some(())?;
                literal(call.args.first()?)
            }
            _ => None,
        }
    }

    fn check_method(&mut self, call: &ExprMethodCall) {
        if call.method != "unwrap_or" && call.method != "unwrap_or_else" {
            return;
        }
        let Some(variable) = self.variable(&call.receiver) else {
            return;
        };
        let fallback = match call.args.first() {
            Some(Expr::Closure(closure)) => literal(&closure.body),
            Some(expr) => literal(expr),
            None => None,
        };
        if fallback.is_some_and(|value| exposes_secret(&variable, &value)) {
            self.found.push((variable, call.receiver.span()));
        }
    }

    fn check_argument(&mut self, field: &syn::Field) {
        let mut variable = None;
        let mut default = None;
        for attribute in field
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("arg") || attr.path().is_ident("clap"))
        {
            let Ok(arguments) =
                attribute.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            else {
                continue;
            };
            for argument in &arguments {
                match argument {
                    Meta::Path(path) if path.is_ident("env") => {
                        variable = field
                            .ident
                            .as_ref()
                            .map(|name| name.to_string().to_ascii_uppercase());
                    }
                    Meta::NameValue(argument) if argument.path.is_ident("env") => {
                        variable = literal(&argument.value);
                    }
                    Meta::NameValue(argument)
                        if argument.path.is_ident("default_value")
                            || argument.path.is_ident("default_value_t") =>
                    {
                        default = literal(&argument.value);
                    }
                    _ => {}
                }
            }
        }
        if let (Some(variable), Some(default)) = (variable, default) {
            if exposes_secret(&variable, &default) {
                self.found.push((variable, field.span()));
            }
        }
    }
}

impl<'ast> Visit<'ast> for Search {
    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        let debug_only = matches!(
            node.cond.as_ref(),
            Expr::Macro(condition)
                if condition.mac.path.is_ident("cfg") && names_debug(&condition.mac.tokens)
        );
        if !debug_only {
            syn::visit::visit_expr_if(self, node);
        } else if let Some((_, otherwise)) = &node.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if !self.skipped.contains(call.method.span()) {
            self.check_method(call);
        }
        syn::visit::visit_expr_method_call(self, call);
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        if !self.skipped.contains(field.span()) {
            self.check_argument(field);
        }
    }
}

fn names_debug(condition: &proc_macro2::TokenStream) -> bool {
    syn::parse2::<syn::Path>(condition.clone()).is_ok_and(|path| path.is_ident("debug_assertions"))
}

fn exposes_secret(variable: &str, fallback: &str) -> bool {
    let vendor_default = matches!(fallback, "postgres" | "mysql" | "root" | "guest");
    !fallback.trim().is_empty() && !vendor_default && is_secret(variable)
}

fn is_secret(variable: &str) -> bool {
    let name = variable.to_ascii_lowercase();
    let words = name.split('_').collect::<Vec<_>>();
    match words.as_slice() {
        [.., "secret" | "password" | "passwd" | "token" | "apikey"] => true,
        [.., kind, "key"] => matches!(
            *kind,
            "api"
                | "secret"
                | "private"
                | "signing"
                | "encryption"
                | "jwt"
                | "hmac"
                | "master"
                | "session"
                | "cookie"
        ),
        _ => false,
    }
}

fn literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(expr) => match &expr.lit {
            Lit::Str(value) => Some(value.value()),
            _ => None,
        },
        Expr::Paren(expr) => literal(&expr.expr),
        Expr::Group(expr) => literal(&expr.expr),
        Expr::Reference(expr) => literal(&expr.expr),
        Expr::MethodCall(call)
            if matches!(
                call.method.to_string().as_str(),
                "to_string" | "to_owned" | "into" | "as_bytes" | "to_vec"
            ) =>
        {
            literal(&call.receiver)
        }
        Expr::Call(call) if call.args.len() == 1 => {
            let Expr::Path(path) = call.func.as_ref() else {
                return None;
            };
            let segments = &path.path.segments;
            (segments.len() == 2 && segments[0].ident == "String" && segments[1].ident == "from")
                .then(|| literal(&call.args[0]))?
        }
        Expr::Block(block) => match block.block.stmts.as_slice() {
            [.., syn::Stmt::Expr(expr, None)] => literal(expr),
            _ => None,
        },
        _ => None,
    }
}
