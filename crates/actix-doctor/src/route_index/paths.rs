use proc_macro2::TokenStream;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::{Expr, ExprLit, Ident, Lit, LitStr, Macro, Path, Token};
use web_doctor_engine::resolution::{last_segment, rooted_segments};
use web_doctor_engine::source_index::ungrouped_expression;

use super::names::ScopeId;
use super::sources::Sources;
use super::types::Constant;

const MAX_DEPTH: usize = 16;

pub(super) trait Variables {
    fn text(&self, path: &Path) -> Option<String>;
}

struct Constants<'s, 'a> {
    sources: &'s Sources<'a>,
    scope: ScopeId,
    depth: usize,
}

impl Variables for Constants<'_, '_> {
    fn text(&self, path: &Path) -> Option<String> {
        let values = self.sources.constants(self.scope, &rooted_segments(path));
        only_text(self.sources, &values, self.depth)
    }
}

pub(super) fn constant_text(sources: &Sources<'_>, function: usize, path: &Path) -> Option<String> {
    only_text(sources, &sources.constants_in(function, path), MAX_DEPTH)
}

fn only_text(sources: &Sources<'_>, values: &[Constant<'_>], depth: usize) -> Option<String> {
    let depth = depth.checked_sub(1)?;
    let mut texts = values.iter().map(|(scope, value)| {
        let scope = Constants {
            sources,
            scope: *scope,
            depth,
        };
        text(value, &scope)
    });
    let first = texts.next()??;
    texts
        .all(|other| other.as_ref() == Some(&first))
        .then_some(first)
}

pub(super) fn text(expr: &Expr, variables: &dyn Variables) -> Option<String> {
    match ungrouped_expression(expr) {
        Expr::Lit(ExprLit { lit, .. }) => literal_text(lit),
        Expr::Reference(reference) => text(&reference.expr, variables),
        Expr::Path(path) if path.qself.is_none() => variables.text(&path.path),
        Expr::Macro(call) => macro_text(&call.mac, variables),
        Expr::MethodCall(call)
            if matches!(
                call.method.to_string().as_str(),
                "as_ref" | "as_str" | "clone" | "into" | "to_owned" | "to_string"
            ) =>
        {
            text(&call.receiver, variables)
        }
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Path(function) if function.path.segments.len() == 2 => {
                let [owner, name] = [0, 1].map(|index| &function.path.segments[index].ident);
                let argument = call.args.first()?;
                (owner == "String" && name == "from")
                    .then(|| text(argument, variables))
                    .flatten()
            }
            _ => None,
        },
        _ => None,
    }
}

fn literal_text(literal: &Lit) -> Option<String> {
    match literal {
        Lit::Str(text) => Some(text.value()),
        Lit::Char(character) => Some(character.value().to_string()),
        Lit::Int(number) => Some(number.base10_digits().to_owned()),
        Lit::Bool(value) => Some(value.value.to_string()),
        _ => None,
    }
}

fn macro_text(call: &Macro, variables: &dyn Variables) -> Option<String> {
    match last_segment(&call.path).as_str() {
        "concat" => {
            let parts = Punctuated::<Expr, Token![,]>::parse_terminated
                .parse2(call.tokens.clone())
                .ok()?;
            parts.iter().map(|part| text(part, variables)).collect()
        }
        "format" => format_text(call.tokens.clone(), variables),
        _ => None,
    }
}

struct FormatArguments {
    template: LitStr,
    positional: Vec<Expr>,
    named: Vec<(Ident, Expr)>,
}

impl Parse for FormatArguments {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut arguments = Self {
            template: input.parse()?,
            positional: Vec::new(),
            named: Vec::new(),
        };
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.peek(Ident) && input.peek2(Token![=]) && !input.peek2(Token![==]) {
                let name = input.parse()?;
                input.parse::<Token![=]>()?;
                arguments.named.push((name, input.parse()?));
            } else if !input.is_empty() {
                arguments.positional.push(input.parse()?);
            }
        }
        Ok(arguments)
    }
}

fn format_text(tokens: TokenStream, variables: &dyn Variables) -> Option<String> {
    let arguments: FormatArguments = syn::parse2(tokens).ok()?;
    let template = arguments.template.value();
    let mut next = 0;
    let mut formatted = String::new();
    let mut rest = template.as_str();
    while let Some(start) = rest.find(['{', '}']) {
        formatted.push_str(&rest[..start]);
        let brace = &rest[start..=start];
        rest = &rest[start + 1..];
        if let Some(after) = rest.strip_prefix(brace) {
            formatted.push_str(brace);
            rest = after;
            continue;
        }
        let (name, after) = rest.split_once('}')?;
        rest = after;
        let value = if name.is_empty() {
            next += 1;
            text(arguments.positional.get(next - 1)?, variables)
        } else if let Ok(index) = name.parse::<usize>() {
            text(arguments.positional.get(index)?, variables)
        } else if let Some((_, value)) = arguments.named.iter().find(|(key, _)| key == name) {
            text(value, variables)
        } else {
            variables.text(&syn::parse_str(name).ok()?)
        };
        formatted.push_str(&value?);
    }
    formatted.push_str(rest);
    Some(formatted)
}
