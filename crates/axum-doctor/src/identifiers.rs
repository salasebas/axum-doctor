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
