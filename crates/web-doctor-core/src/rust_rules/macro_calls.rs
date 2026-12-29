use std::collections::BTreeMap;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream, Parser};
use syn::spanned::Spanned;
use syn::visit::Visit;

use super::test_context::{is_test_only, TestCode};
use super::Source;
use crate::{DiagnosticBuilder, RuleMetadata};

const QUOTING_MACROS: [&str; 6] = [
    "macro_rules",
    "stringify",
    "quote",
    "quote_spanned",
    "parse_quote",
    "parse_quote_spanned",
];

pub(super) fn production_calls(
    file: Source<'_>,
    syntax: &syn::File,
    names: &[&str],
) -> BTreeMap<usize, usize> {
    if !names.iter().any(|name| file.text.contains(name)) {
        return BTreeMap::new();
    }
    let mut calls = MacroCalls {
        names,
        spans: Vec::new(),
    };
    calls.visit_file(syntax);
    let test_code = TestCode::find(syntax);
    let mut positions = BTreeMap::new();
    for start in calls
        .spans
        .into_iter()
        .filter(|span| !test_code.contains(*span))
        .map(|span| span.start())
    {
        positions.entry(start.line).or_insert(start.column + 1);
    }
    positions
}

pub(super) fn diagnostic<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    (line, column): (usize, usize),
) -> DiagnosticBuilder {
    let text = file.text.lines().nth(line - 1).unwrap_or_default();
    metadata
        .diagnostic_builder()
        .package(file.package)
        .span(crate::SourceSpan::new(file.path, line, column))
        .evidence("source", text.trim())
        .fingerprint(format!(
            "{}:{}:{}:{line}",
            metadata.id, file.package, file.path
        ))
}

struct MacroCalls<'a> {
    names: &'a [&'a str],
    spans: Vec<Span>,
}

impl MacroCalls<'_> {
    fn call(&mut self, path: &str, span: Span, arguments: TokenStream) {
        let name = path.rsplit("::").next().unwrap_or(path);
        if QUOTING_MACROS.contains(&name) {
            return;
        }
        if self
            .names
            .contains(&path.strip_prefix("std::").unwrap_or(path))
        {
            self.spans.push(span);
        }
        self.scan(arguments);
    }

    fn scan(&mut self, tokens: TokenStream) {
        let tokens = tokens.into_iter().collect::<Vec<_>>();
        for (index, token) in tokens.iter().enumerate() {
            if let TokenTree::Group(group) = token {
                if gates_test_code(&tokens[..=index]) {
                    return self.scan(after_gated_code(&tokens[index + 1..]));
                }
                match invoked_path(&tokens[..index]) {
                    Some((path, span)) => self.call(&path, span, group.stream()),
                    None => self.scan(group.stream()),
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for MacroCalls<'_> {
    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        let path = call
            .path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect::<Vec<_>>()
            .join("::");
        self.call(&path, call.path.span(), call.tokens.clone());
    }
}

fn gates_test_code(tokens: &[TokenTree]) -> bool {
    let [.., pound @ TokenTree::Punct(punct), attribute] = tokens else {
        return false;
    };
    punct.as_char() == '#'
        && syn::Attribute::parse_outer
            .parse2([pound.clone(), attribute.clone()].into_iter().collect())
            .is_ok_and(|attrs| is_test_only(&attrs))
}

fn after_gated_code(tokens: &[TokenTree]) -> TokenStream {
    after_syntax::<syn::Stmt>(tokens)
        .or_else(|_| after_syntax::<syn::Arm>(tokens))
        .unwrap_or_else(|_| {
            tokens
                .iter()
                .skip_while(|token| !ends_gated_code(token))
                .skip(1)
                .cloned()
                .collect()
        })
}

fn after_syntax<T: Parse>(tokens: &[TokenTree]) -> syn::Result<TokenStream> {
    let rest = |input: ParseStream<'_>| {
        input.parse::<T>()?;
        input.parse()
    };
    rest.parse2(tokens.iter().cloned().collect())
}

fn ends_gated_code(token: &TokenTree) -> bool {
    match token {
        TokenTree::Punct(punct) => matches!(punct.as_char(), ';' | ','),
        TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
        _ => false,
    }
}

fn invoked_path(before_group: &[TokenTree]) -> Option<(String, Span)> {
    let before_group = match before_group {
        [definition @ .., TokenTree::Ident(_)] => definition,
        call => call,
    };
    let [rest @ .., TokenTree::Ident(name), TokenTree::Punct(bang)] = before_group else {
        return None;
    };
    if bang.as_char() != '!' {
        return None;
    }
    let mut path = name.to_string();
    let mut span = name.span();
    let mut rest = rest;
    while let [before @ .., TokenTree::Ident(qualifier), TokenTree::Punct(first), TokenTree::Punct(second)] =
        rest
    {
        if first.as_char() != ':' || second.as_char() != ':' {
            break;
        }
        path = format!("{qualifier}::{path}");
        span = qualifier.span();
        rest = before;
    }
    Some((path, span))
}
