use std::collections::BTreeMap;

use proc_macro2::Span;
use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::Expr;
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::{Function, FunctionIndex};
use web_doctor_engine::identifiers::identifiers;
use web_doctor_engine::source_index::LocalValues;
use web_doctor_engine::visit_production_code;

use super::body::is_multipart;
use super::upload::{Source, Upload};

/// A multipart form read from a request the code built itself, which drops the configured limit.
pub(in crate::rules) struct RebuiltForm {
    pub(in crate::rules) package: String,
    pub(in crate::rules) span: SourceSpan,
    pub(in crate::rules) own_limit: u64,
}

pub(in crate::rules) fn rebuilt_forms(index: &FunctionIndex<'_>) -> Vec<RebuiltForm> {
    let mut forms = BTreeMap::new();
    for function in &index.functions {
        let mut visitor = FormVisitor {
            index,
            function,
            requests: LocalValues::default(),
            forms: Vec::new(),
        };
        visitor.visit_block(function.block);
        if visitor.forms.is_empty()
            || identifiers(function.block.to_token_stream())
                .iter()
                .any(|name| name == "extensions_mut")
        {
            continue;
        }
        let source = Source::Block(function.block);
        let Some(own_limit) = Upload::inspect(index, function, source).own_limit else {
            continue;
        };
        for span in visitor.forms {
            let start = span.start();
            let span = function.file.span_at(start.line, start.column + 1);
            let key = (span.file.to_string(), span.line, span.column);
            forms.entry(key).or_insert_with(|| RebuiltForm {
                package: function.file.package.clone(),
                span,
                own_limit,
            });
        }
    }
    forms.into_values().collect()
}

struct FormVisitor<'a> {
    index: &'a FunctionIndex<'a>,
    function: &'a Function<'a>,
    requests: LocalValues<()>,
    forms: Vec<Span>,
}

impl FormVisitor<'_> {
    fn is_rebuilt(&self, expr: &Expr) -> bool {
        self.requests.get(expr).is_some() || self.builds_request(expr)
    }

    fn builds_request(&self, mut expr: &Expr) -> bool {
        loop {
            expr = match expr {
                Expr::Try(expr) => &expr.expr,
                Expr::MethodCall(call) if call.method != "extension" => &call.receiver,
                Expr::Call(call) => {
                    return matches!(
                        self.called(&call.func).as_str(),
                        "axum::http::Request::builder"
                            | "http::Request::builder"
                            | "axum::extract::Request::builder"
                    )
                }
                _ => return false,
            };
        }
    }

    fn called(&self, function: &Expr) -> String {
        let Expr::Path(path) = function else {
            return String::new();
        };
        self.index
            .canonical_path(self.function, &path.path)
            .join("::")
    }
}

impl<'ast> Visit<'ast> for FormVisitor<'_> {
    visit_production_code!('ast);

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let outer = self.requests.clone();
        visit::visit_block(self, block);
        self.requests = outer;
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        let is_rebuilt = local
            .init
            .as_ref()
            .is_some_and(|init| self.is_rebuilt(&init.expr));
        self.requests.bind(&local.pat, is_rebuilt.then_some(()));
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        let outer = self.requests.clone();
        for input in &closure.inputs {
            self.requests.bind(input, None);
        }
        self.visit_expr(&closure.body);
        self.requests = outer;
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        visit::visit_expr_call(self, call);
        let reads_form = self
            .called(&call.func)
            .strip_suffix("::from_request")
            .is_some_and(is_multipart);
        if reads_form && call.args.first().is_some_and(|arg| self.is_rebuilt(arg)) {
            self.forms.push(call.func.span());
        }
    }
}
