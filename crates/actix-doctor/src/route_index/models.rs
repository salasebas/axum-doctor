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
}

pub(super) fn macro_model(call: &Macro) -> Option<MacroModel> {
    Some(match last_segment(&call.path).as_str() {
        "services" | "vec" => MacroModel::List,
        "panic" | "todo" | "unimplemented" | "unreachable" => MacroModel::Panics,
        "bail" => MacroModel::Returns,
        "ensure" => MacroModel::MayReturn,
        "assert" | "assert_eq" | "assert_ne" | "cfg" | "column" | "concat" | "dbg" | "debug"
        | "debug_assert" | "debug_assert_eq" | "debug_assert_ne" | "env" | "eprint"
        | "eprintln" | "error" | "file" | "format" | "format_args" | "include_bytes"
        | "include_str" | "info" | "json" | "line" | "log" | "matches" | "module_path"
        | "option_env" | "print" | "println" | "stringify" | "trace" | "warn" => MacroModel::Reads,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallModel {
    ProcessExit,
    Failure,
    EmptyList,
    Wrapper,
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
        (_, "Ok" | "Some") | (Some("Arc" | "Box" | "Rc"), "new") => CallModel::Wrapper,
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
pub(super) struct TokenEffects {
    pub(super) names: Vec<String>,
    pub(super) changed: Vec<String>,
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
        let is_name = |place: Option<usize>, text: &str| {
            let token = place.and_then(|place| tokens.get(place));
            matches!(token, Some(TokenTree::Ident(name)) if name == text)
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
                    name => {
                        let calls = match (tokens.get(place + 1), tokens.get(place + 2)) {
                            (Some(TokenTree::Punct(dot)), Some(TokenTree::Ident(method))) => {
                                let is_call =
                                    matches!(tokens.get(place + 3), Some(TokenTree::Group(_)));
                                dot.as_char() == '.'
                                    && !(is_call && only_reads(&method.to_string()))
                            }
                            _ => false,
                        };
                        let is_borrowed =
                            is_name(before, "mut") && is_punct(place.checked_sub(2), '&');
                        if calls || is_borrowed {
                            self.changed.push(name.to_owned());
                        }
                        self.names.push(name.to_owned());
                    }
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
