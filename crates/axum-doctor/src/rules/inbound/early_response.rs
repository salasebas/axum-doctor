use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprClosure, ExprPath, ExprReturn, ExprTry, LitStr, Macro, Stmt};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::{is_test_statement, production_arms, Function, FunctionIndex};
use web_doctor_engine::identifiers::identifiers;
use web_doctor_engine::visit_production_code;

use super::deadline::{closure_has_deadline, function_has_deadline};
use super::order::{may_set_cors, Order, TIMEOUT};

pub(super) fn function_order(index: &FunctionIndex<'_>, id: usize, span: SourceSpan) -> Order {
    let function = &index.functions[id];
    let mut answers = EarlyAnswers::new(index, function);
    answers.visit_block(function.block);
    answers.block_value(function.block);
    let name = function.signature.ident.to_string();
    answers.order(name, || function_has_deadline(index, id), span)
}

pub(super) fn closure_order(
    index: &FunctionIndex<'_>,
    caller: &Function<'_>,
    closure: &ExprClosure,
    span: SourceSpan,
) -> Order {
    let mut answers = EarlyAnswers::new(index, caller);
    match closure.body.as_ref() {
        Expr::Async(body) => {
            answers.visit_block(&body.block);
            answers.block_value(&body.block);
        }
        body => {
            answers.visit_expr(body);
            answers.value(body);
        }
    }
    let name = "middleware closure".to_owned();
    answers.order(name, || closure_has_deadline(index, caller, closure), span)
}

struct EarlyAnswers<'p> {
    index: &'p FunctionIndex<'p>,
    function: &'p Function<'p>,
    status: Option<&'static str>,
    sets_cors: bool,
}

impl<'p> EarlyAnswers<'p> {
    const fn new(index: &'p FunctionIndex<'p>, function: &'p Function<'p>) -> Self {
        Self {
            index,
            function,
            status: None,
            sets_cors: false,
        }
    }

    fn order(self, name: String, has_deadline: impl FnOnce() -> bool, span: SourceSpan) -> Order {
        if self.sets_cors || may_set_cors(&name) {
            return Order::unconfirmed_cors();
        }
        let status = self.status.or_else(|| has_deadline().then_some(TIMEOUT));
        status.map_or_else(Order::default, |status| {
            Order::rejecting(name, status, span)
        })
    }

    fn block_value(&mut self, block: &Block) {
        if let Some(Stmt::Expr(expr, None)) = block
            .stmts
            .last()
            .filter(|statement| !is_test_statement(statement))
        {
            self.value(expr);
        }
    }

    fn value(&mut self, expr: &Expr) {
        match expr {
            Expr::Block(block) => self.block_value(&block.block),
            Expr::Paren(expr) => self.value(&expr.expr),
            Expr::If(branch) => {
                self.block_value(&branch.then_branch);
                if let Some((_, otherwise)) = &branch.else_branch {
                    self.value(otherwise);
                }
            }
            Expr::Match(expr) => {
                for arm in production_arms(expr) {
                    self.value(&arm.body);
                }
            }
            answer => self.answer(answer),
        }
    }

    fn answer(&mut self, expr: &Expr) {
        if self.status.is_some() {
            return;
        }
        let mut found = StatusNames::default();
        found.visit_expr(expr);
        self.status = found.status.or_else(|| {
            found.calls.iter().find_map(|path| {
                let id = self.index.resolve(self.function, path)?;
                let mut helper = StatusNames::default();
                helper.visit_block(self.index.functions[id].block);
                helper.status
            })
        });
    }

    fn note_cors(&mut self, name: &str) {
        self.sets_cors |= name
            .to_ascii_lowercase()
            .replace('-', "_")
            .contains("access_control_allow_origin");
    }
}

impl<'ast> Visit<'ast> for EarlyAnswers<'_> {
    visit_production_code!('ast);

    fn visit_expr_return(&mut self, expr: &'ast ExprReturn) {
        visit::visit_expr_return(self, expr);
        if let Some(expr) = &expr.expr {
            self.value(expr);
        }
    }

    fn visit_expr_try(&mut self, expr: &'ast ExprTry) {
        visit::visit_expr_try(self, expr);
        self.answer(&expr.expr);
    }

    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        let status = self.status;
        visit::visit_expr_closure(self, closure);
        self.status = status;
    }

    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        if let Some(segment) = path.path.segments.last() {
            self.note_cors(&segment.ident.to_string());
        }
    }

    fn visit_lit_str(&mut self, text: &'ast LitStr) {
        self.note_cors(&text.value());
    }
}

#[derive(Default)]
struct StatusNames<'ast> {
    status: Option<&'static str>,
    calls: Vec<&'ast syn::Path>,
}

impl StatusNames<'_> {
    fn note(&mut self, name: &str) {
        self.status = self.status.or_else(|| hidden_status(name));
    }
}

impl<'ast> Visit<'ast> for StatusNames<'ast> {
    visit_production_code!('ast);

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(function) = call.func.as_ref() {
            self.calls.push(&function.path);
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_binary(&mut self, _: &'ast syn::ExprBinary) {}

    fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
        self.note(&segment.ident.to_string());
    }

    fn visit_macro(&mut self, item: &'ast Macro) {
        for name in identifiers(item.tokens.clone()) {
            self.note(&name.to_string());
        }
    }
}

fn hidden_status(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().replace('_', "").as_str() {
        "unauthorized" | "unauthenticated" => "401",
        "requesttimeout" => "408",
        "payloadtoolarge" | "contenttoolarge" => "413",
        "toomanyrequests" | "ratelimited" | "ratelimitexceeded" => "429",
        _ => return None,
    })
}
