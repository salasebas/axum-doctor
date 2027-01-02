use std::collections::BTreeSet;

use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, Expr, FnArg, Ident, Lit, Pat, Stmt};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::{production_arms, Function, FunctionIndex};
use web_doctor_engine::identifiers::identifiers;
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::visit_production_code;

use super::body::{extractor, is_multipart};
use super::upload_sizes::size_limits;

const DEFAULT_BODY_LIMIT: u64 = 2 * 1024 * 1024;
const MAX_CONSTANT_DEPTH: usize = 8;

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Block(&'a Block),
    Expr(&'a Expr),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Upload {
    pub(super) own_limit: Option<u64>,
    pub(super) hidden_rejection: Option<SourceSpan>,
}

impl Upload {
    pub(super) fn inspect(
        index: &FunctionIndex<'_>,
        function: &Function<'_>,
        source: Source<'_>,
    ) -> Self {
        let mut reader = Reader {
            index,
            function,
            visited: BTreeSet::new(),
            upload: Self::default(),
            distinguishes_size: false,
        };
        reader.raise_limit(source);
        match source {
            Source::Block(block) => reader.visit_block(block),
            Source::Expr(expr) => reader.visit_expr(expr),
        }
        if reader.distinguishes_size {
            reader.upload.hidden_rejection = None;
        }
        reader.upload
    }
}

struct Reader<'a> {
    index: &'a FunctionIndex<'a>,
    function: &'a Function<'a>,
    visited: BTreeSet<usize>,
    upload: Upload,
    distinguishes_size: bool,
}

impl Reader<'_> {
    fn raise_limit(&mut self, source: Source<'_>) {
        let package = &self.function.file.package;
        let limits = size_limits(source)
            .into_iter()
            .filter_map(|limit| constant(self.index, package, limit, 0))
            .filter(|bytes| *bytes > DEFAULT_BODY_LIMIT);
        self.upload.own_limit = self.upload.own_limit.max(limits.max());
    }

    fn hides_rejection(&mut self, error: &Pat, body: &Expr) {
        if self.upload.hidden_rejection.is_some() || !always_bad_request(error, body) {
            return;
        }
        let start = body.span().start();
        self.upload.hidden_rejection =
            Some(self.function.file.span_at(start.line, start.column + 1));
    }

    fn follow(&mut self, id: usize) {
        let function = &self.index.functions[id];
        let receives_form = function.signature.inputs.iter().any(|input| {
            let FnArg::Typed(input) = input else {
                return false;
            };
            let ty = match input.ty.as_ref() {
                syn::Type::Reference(reference) => &reference.elem,
                ty => ty,
            };
            extractor(self.index, function, ty).is_some_and(|name| is_multipart(&name))
        });
        if receives_form {
            if self.visited.insert(id) {
                let caller = std::mem::replace(&mut self.function, function);
                self.raise_limit(Source::Block(function.block));
                self.visit_block(function.block);
                self.function = caller;
            }
        } else if identifiers(function.block.to_token_stream())
            .iter()
            .any(|name| name == "CONTENT_LENGTH")
        {
            self.distinguishes_size = true;
        }
    }
}

impl<'ast> Visit<'ast> for Reader<'_> {
    visit_production_code!('ast);

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.distinguishes_size |= call.method == "status";
        if call.method == "map_err" && reads_next_field(&call.receiver) {
            if let Some(Expr::Closure(closure)) = call.args.first() {
                if let Some(error) = closure.inputs.first() {
                    self.hides_rejection(error, &closure.body);
                }
            }
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_match(&mut self, expr: &'ast syn::ExprMatch) {
        if reads_next_field(&expr.expr) {
            let errors = expr
                .arms
                .iter()
                .filter_map(|arm| match &arm.pat {
                    Pat::TupleStruct(pat) if pat.path.is_ident("Err") => {
                        Some((pat.elems.first()?, arm))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            if let [(error, arm)] = errors.as_slice() {
                if arm.guard.is_none() {
                    self.hides_rejection(error, &arm.body);
                }
            }
        }
        visit::visit_expr_match(self, expr);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(path) = call.func.as_ref() {
            if let Some(id) = self.index.resolve(self.function, &path.path) {
                self.follow(id);
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.distinguishes_size |= last_segment(path) == "CONTENT_LENGTH";
        visit::visit_path(self, path);
    }
}

fn reads_next_field(expr: &Expr) -> bool {
    match expr {
        Expr::Await(expr) => {
            matches!(expr.base.as_ref(), Expr::MethodCall(call) if call.method == "next_field")
        }
        Expr::Paren(expr) => reads_next_field(&expr.expr),
        _ => false,
    }
}

fn always_bad_request(error: &Pat, body: &Expr) -> bool {
    let error = match error {
        Pat::Wild(_) => None,
        Pat::Ident(pat) => Some(&pat.ident),
        _ => return false,
    };
    let mut mapping = ErrorMapping {
        error,
        inspects_error: false,
    };
    mapping.visit_expr(body);
    let mut exits = Exits { all_bad: true };
    exits.visit_expr(body);
    !mapping.inspects_error && exits.all_bad && is_bad_request(body)
}

/// Whether every value this expression can produce names a bad request.
fn is_bad_request(expr: &Expr) -> bool {
    match expr {
        Expr::Block(expr) => ends_in_bad_request(&expr.block),
        Expr::If(expr) => {
            let otherwise = expr.else_branch.as_ref();
            ends_in_bad_request(&expr.then_branch)
                && otherwise.is_some_and(|(_, expr)| is_bad_request(expr))
        }
        Expr::Match(expr) => production_arms(expr).all(|arm| is_bad_request(&arm.body)),
        _ => {
            let mut outcome = Outcome { bad_request: false };
            visit::visit_expr(&mut outcome, expr);
            outcome.bad_request
        }
    }
}

fn ends_in_bad_request(block: &Block) -> bool {
    match block.stmts.last() {
        Some(Stmt::Expr(expr, None) | Stmt::Expr(expr @ Expr::Return(_), _)) => {
            is_bad_request(expr)
        }
        _ => false,
    }
}

struct Outcome {
    bad_request: bool,
}

impl<'ast> Visit<'ast> for Outcome {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.bad_request = self.bad_request || is_bad_request(expr);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.bad_request |= matches!(
            last_segment(path).as_str(),
            "BAD_REQUEST" | "BadRequest" | "bad_request"
        );
    }
}

struct Exits {
    all_bad: bool,
}

impl<'ast> Visit<'ast> for Exits {
    visit_production_code!('ast);

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}

    fn visit_expr_try(&mut self, _: &'ast syn::ExprTry) {
        self.all_bad = false;
    }

    fn visit_expr_return(&mut self, expr: &'ast syn::ExprReturn) {
        self.all_bad &= expr.expr.as_deref().is_some_and(is_bad_request);
    }
}

struct ErrorMapping<'a> {
    error: Option<&'a Ident>,
    inspects_error: bool,
}

impl ErrorMapping<'_> {
    fn is_error(&self, expr: &Expr) -> bool {
        matches!((self.error, expr), (Some(error), Expr::Path(path)) if path.path.is_ident(error))
    }
}

impl<'ast> Visit<'ast> for ErrorMapping<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if self.is_error(expr) {
            self.inspects_error = true;
        } else {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let describes = call.method == "to_string" || call.method == "body_text";
        if !(describes && self.is_error(&call.receiver)) {
            visit::visit_expr_method_call(self, call);
        }
    }
}

fn constant(index: &FunctionIndex<'_>, package: &str, expr: &Expr, depth: usize) -> Option<u64> {
    if depth > MAX_CONSTANT_DEPTH {
        return None;
    }
    let value = |expr| constant(index, package, expr, depth + 1);
    match expr {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Int(number) => number.base10_parse().ok(),
            _ => None,
        },
        Expr::Paren(expr) => value(&expr.expr),
        Expr::Group(expr) => value(&expr.expr),
        Expr::Cast(expr) => value(&expr.expr),
        Expr::Binary(expr) => {
            let (left, right) = (value(&expr.left)?, value(&expr.right)?);
            match expr.op {
                BinOp::Add(_) => left.checked_add(right),
                BinOp::Sub(_) => left.checked_sub(right),
                BinOp::Mul(_) => left.checked_mul(right),
                BinOp::Shl(_) => left.checked_mul(1_u64.checked_shl(right.try_into().ok()?)?),
                _ => None,
            }
        }
        Expr::Path(path) => {
            let segments = &path.path.segments;
            let owner = segments.iter().rev().nth(1).map(|owner| &owner.ident);
            if owner.is_some_and(|owner| owner == "usize" || owner == "u64" || owner == "u32") {
                return None;
            }
            let mut values = index
                .constants(package, &last_segment(&path.path))
                .iter()
                .map(|expr| value(expr));
            let first = values.next()??;
            values.all(|other| other == Some(first)).then_some(first)
        }
        _ => None,
    }
}
