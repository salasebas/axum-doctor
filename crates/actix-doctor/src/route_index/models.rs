//! What the evaluator understands. `unmodelled.rs` applies the worst case to the rest.

use proc_macro2::{TokenStream, TokenTree};
use syn::{Expr, Macro, Path};
use web_doctor_engine::resolution::last_segment;

pub(super) fn runs_every_part(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Index(_) | Expr::Infer(_) | Expr::Range(_) | Expr::Repeat(_) | Expr::Unary(_)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MacroModel {
    List,
    Panics,
    Returns,
    MayReturn,
    Reads,
    Constant,
}

pub(super) fn macro_model(call: &Macro) -> Option<MacroModel> {
    Some(match last_segment(&call.path).as_str() {
        "services" | "vec" => MacroModel::List,
        "panic" | "todo" | "unimplemented" | "unreachable" => MacroModel::Panics,
        "bail" => MacroModel::Returns,
        "ensure" => MacroModel::MayReturn,
        "assert" | "assert_eq" | "assert_ne" | "dbg" | "debug" | "debug_assert"
        | "debug_assert_eq" | "debug_assert_ne" | "eprint" | "eprintln" | "error" | "format"
        | "format_args" | "info" | "json" | "log" | "matches" | "print" | "println" | "trace"
        | "warn" => MacroModel::Reads,
        "cfg" | "column" | "concat" | "env" | "file" | "include_bytes" | "include_str" | "line"
        | "module_path" | "option_env" | "stringify" => MacroModel::Constant,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallModel {
    ProcessExit,
    Failure,
    EmptyList,
    Wrapper,
    Pointer,
}

pub(super) fn call_model(path: &Path) -> Option<CallModel> {
    let mut names = path
        .segments
        .iter()
        .rev()
        .map(|name| name.ident.to_string());
    let name = names.next()?;
    let owner = names.next();
    Some(match (owner.as_deref(), name.as_str()) {
        (Some("process"), "abort" | "exit") => CallModel::ProcessExit,
        (None, "Err") => CallModel::Failure,
        (Some("Vec"), "new" | "with_capacity") => CallModel::EmptyList,
        (_, "Ok" | "Some") => CallModel::Wrapper,
        (Some("Arc" | "Box" | "Rc"), "new") => CallModel::Pointer,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WrapperMethod {
    Same,
    Unwrap,
    Map,
    Alternative { is_lazy: bool },
    Take,
}

pub(super) fn wrapper_method(name: &str, arguments: usize) -> Option<WrapperMethod> {
    Some(match (name, arguments) {
        ("expect", 1) | ("unwrap", 0) => WrapperMethod::Unwrap,
        ("as_ref" | "clone" | "into" | "ok" | "to_owned", 0)
        | ("context" | "inspect_err" | "map_err" | "ok_or" | "ok_or_else" | "with_context", 1) => {
            WrapperMethod::Same
        }
        ("and_then" | "map", 1) => WrapperMethod::Map,
        ("or" | "unwrap_or", 1) | ("unwrap_or_default", 0) => {
            WrapperMethod::Alternative { is_lazy: false }
        }
        ("or_else" | "unwrap_or_else", 1) => WrapperMethod::Alternative { is_lazy: true },
        ("take", 0) => WrapperMethod::Take,
        _ => return None,
    })
}

pub(super) fn only_reads(method: &str) -> bool {
    method.starts_with("to_")
        || method.starts_with("trim")
        || method.starts_with("is_")
        || matches!(
            method,
            "as_bytes"
                | "as_deref"
                | "as_ref"
                | "as_slice"
                | "as_str"
                | "chars"
                | "clone"
                | "cloned"
                | "concat"
                | "contains"
                | "copied"
                | "ends_with"
                | "expect"
                | "first"
                | "get"
                | "into"
                | "into_iter"
                | "iter"
                | "join"
                | "last"
                | "len"
                | "split"
                | "starts_with"
                | "strip_prefix"
                | "strip_suffix"
                | "unwrap"
        )
}

pub(super) fn borrows(method: &str) -> bool {
    only_reads(method)
        && !matches!(
            method,
            "cloned" | "copied" | "expect" | "into" | "into_iter" | "unwrap"
        )
}

pub(super) fn keeps_type(method: &str) -> bool {
    matches!(
        method,
        "as_deref" | "as_ref" | "clone" | "cloned" | "expect" | "to_owned" | "unwrap"
    )
}

#[derive(Default)]
pub(super) struct MacroArguments {
    pub(super) expressions: Vec<Expr>,
    pub(super) assigned: Vec<String>,
    pub(super) rest: TokenStream,
}

impl MacroArguments {
    pub(super) fn of(call: &Macro) -> Self {
        let has_pattern = last_segment(&call.path) == "matches";
        let tokens: Vec<TokenTree> = call.tokens.clone().into_iter().collect();
        let parts = tokens.split(|token| is_sign(token, ',') || is_sign(token, ';'));
        let mut arguments = Self::default();
        for (place, part) in parts.enumerate() {
            let (name, value) = field_value(part);
            arguments.assigned.extend(name);
            match syn::parse2(value.iter().cloned().collect()) {
                Ok(expr) if place == 0 || !has_pattern => arguments.expressions.push(expr),
                _ => arguments.rest.extend(value.iter().cloned()),
            }
        }
        arguments
    }
}

fn field_value(tokens: &[TokenTree]) -> (Option<String>, &[TokenTree]) {
    let is_path = |token: &TokenTree| matches!(token, TokenTree::Ident(_)) || is_sign(token, '.');
    let end = tokens.iter().take_while(|token| is_path(token)).count();
    let (name, value) = match (tokens.first(), &tokens[end..]) {
        (Some(TokenTree::Ident(name)), [sign, value @ ..])
            if is_sign(sign, '=') && !starts_with(value, &['=', '>']) =>
        {
            (Some(name.to_string()), value)
        }
        (Some(TokenTree::Ident(_)), [sign, value @ ..])
            if is_sign(sign, ':') && !starts_with(value, &[':']) =>
        {
            (None, value)
        }
        _ => (None, tokens),
    };
    match value {
        [sign, value @ ..] if is_sign(sign, '%') || is_sign(sign, '?') => (name, value),
        value => (name, value),
    }
}

fn starts_with(tokens: &[TokenTree], signs: &[char]) -> bool {
    let first = tokens.first();
    first.is_some_and(|token| signs.iter().any(|sign| is_sign(token, *sign)))
}

fn is_sign(token: &TokenTree, sign: char) -> bool {
    matches!(token, TokenTree::Punct(punct) if punct.as_char() == sign)
}

#[derive(Default)]
pub(super) struct TokenEffects {
    pub(super) names: Vec<String>,
    pub(super) may_return: bool,
    pub(super) may_break: bool,
}

impl TokenEffects {
    pub(super) fn of(tokens: TokenStream) -> Self {
        let mut effects = Self::default();
        effects.read(tokens);
        effects
    }

    fn read(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let is_punct = |place: Option<usize>, sign: char| {
            let token = place.and_then(|place| tokens.get(place));
            matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == sign)
        };
        for (place, token) in tokens.iter().enumerate() {
            let before = place.checked_sub(1);
            let follows_one =
                |sign| is_punct(before, sign) && !is_punct(place.checked_sub(2), sign);
            match token {
                TokenTree::Ident(name) => match name.to_string().as_str() {
                    "return" | "bail" | "ensure" => self.may_return = true,
                    "break" | "continue" => self.may_break = true,
                    _ if follows_one('.') || follows_one('&') => {}
                    name => self.names.push(name.to_owned()),
                },
                TokenTree::Punct(punct) if punct.as_char() == '?' => {
                    let previous = before.and_then(|place| tokens.get(place));
                    self.may_return |=
                        matches!(previous, Some(TokenTree::Ident(_) | TokenTree::Group(_)));
                }
                TokenTree::Group(group) => self.read(group.stream()),
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }
}
