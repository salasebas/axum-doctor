use std::collections::BTreeSet;

use proc_macro2::{Ident, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ext::IdentExt;
use web_doctor_core::rust_rules::TestCode;

pub(crate) fn identifiers(tokens: TokenStream) -> Vec<Ident> {
    let mut names = Vec::new();
    for token in tokens {
        match token {
            TokenTree::Ident(ident) => names.push(ident),
            TokenTree::Group(group) => names.extend(identifiers(group.stream())),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
    names
}

pub(crate) fn production_identifiers(syntax: &impl ToTokens, tests: &TestCode) -> BTreeSet<String> {
    identifiers(syntax.to_token_stream())
        .into_iter()
        .filter(|ident| !tests.contains(ident.span()))
        .map(|ident| ident.unraw().to_string())
        .collect()
}

pub(crate) fn is_identifier(name: &str) -> bool {
    syn::parse_str::<Ident>(name).is_ok_and(|ident| ident.unraw() == name)
}

pub(crate) fn last_name(path: &syn::Path) -> String {
    path.segments
        .last()
        .map(|part| part.ident.unraw().to_string())
        .unwrap_or_default()
}

pub(crate) fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut after_lowercase = false;
    for c in name.chars() {
        if c == '_' || (c.is_ascii_uppercase() && after_lowercase) {
            words.push(String::new());
        }
        if c != '_' {
            if let Some(word) = words.last_mut() {
                word.push(c.to_ascii_lowercase());
            }
        }
        after_lowercase = c.is_ascii_lowercase();
    }
    words
}
