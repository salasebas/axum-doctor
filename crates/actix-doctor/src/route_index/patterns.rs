use syn::{Expr, Pat};
use web_doctor_engine::resolution::last_segment;

use crate::routing::services::{Cause, Presence};

use super::changes::{binds_names, borrows_mutably, is_binding};
use super::evaluate::Evaluator;
use super::models::TokenEffects;
use super::types::is_trait_object;
use super::unmodelled::{Gap, Syntax};
use super::values::Value;

impl<'a> Evaluator<'a> {
    pub(super) fn match_on(
        &mut self,
        matched: &'a Expr,
        pat: &Pat,
        value: Value<'a>,
        part: &Value<'a>,
    ) {
        if borrows_mutably(pat) {
            self.may_change(matched, Gap::at(Cause::Value, matched));
        }
        self.bind(pat, value, part);
    }

    pub(super) fn bind(&mut self, pat: &Pat, value: Value<'a>, part: &Value<'a>) {
        match pat {
            Pat::Ident(pat) if !is_binding(pat) => {}
            Pat::Ident(pat) => {
                if let Some((_, pat)) = &pat.subpat {
                    self.bind(pat, part.clone(), part);
                }
                let is_reference = pat.by_ref.is_some();
                let is_mutable = pat.mutability.is_some();
                let is_unknown = match value {
                    Value::Config(_) => false,
                    _ if is_reference => is_mutable || value.holds_app(),
                    _ => is_mutable && value.is_text(),
                };
                let value = if is_unknown { part.clone() } else { value };
                let is_mutable = is_mutable && !is_reference;
                self.state.bind(pat.ident.to_string(), value, is_mutable);
            }
            Pat::Type(pat) => {
                let is_mutable = matches!(&*pat.pat, Pat::Ident(pat) if pat.mutability.is_some());
                let value = if is_mutable && is_trait_object(&pat.ty) {
                    value.without_type()
                } else {
                    value
                };
                self.bind(&pat.pat, value, part);
            }
            Pat::Paren(pat) => self.bind(&pat.pat, value, part),
            Pat::Reference(pat) => self.bind(&pat.pat, value, part),
            Pat::TupleStruct(tuple) if tuple.elems.len() == 1 => {
                match last_segment(&tuple.path).as_str() {
                    "Ok" | "Some" => self.bind(&tuple.elems[0], value.into_success(), part),
                    "Err" => self.bind(&tuple.elems[0], part.clone(), part),
                    _ => self.bind_unknown(pat, &value, part),
                }
            }
            Pat::Tuple(tuple) => match value {
                Value::List(values) if has_places(&values, tuple.elems.len()) => {
                    for (pat, value) in tuple.elems.iter().zip(values.into_values()) {
                        if matches!(pat, Pat::Wild(_)) {
                            self.record_apps(&value);
                        }
                        self.bind(pat, value, part);
                    }
                }
                value => self.bind_unknown(pat, &value, part),
            },
            Pat::Lit(_) | Pat::Path(_) | Pat::Range(_) | Pat::Rest(_) | Pat::Wild(_) => {}
            pat => self.bind_unknown(pat, &value, part),
        }
    }

    fn bind_unknown(&mut self, pat: &Pat, value: &Value<'a>, part: &Value<'a>) {
        let parts: Vec<&Pat> = match pat {
            Pat::Tuple(pat) => pat.elems.iter().collect(),
            Pat::TupleStruct(pat) => pat.elems.iter().collect(),
            Pat::Slice(pat) => pat.elems.iter().collect(),
            Pat::Struct(pat) => pat.fields.iter().map(|field| field.pat.as_ref()).collect(),
            Pat::Or(pat) => pat.cases.iter().collect(),
            _ => Vec::new(),
        };
        let hidden = match pat {
            Pat::Macro(pat) => TokenEffects::of(pat.mac.tokens.clone()).names,
            Pat::Verbatim(tokens) => TokenEffects::of(tokens.clone()).names,
            _ => Vec::new(),
        };
        if binds_names(pat) || !hidden.is_empty() {
            let syntax = Syntax::Pattern(pat);
            let cause = Cause::Value;
            self.give_away(value, Gap { cause, syntax });
        }
        for pat in parts {
            self.bind(pat, part.clone(), part);
        }
        for name in hidden {
            self.state.bind(name, part.clone(), true);
        }
    }
}

fn has_places(values: &super::ordered::Ordered<Value<'_>>, count: usize) -> bool {
    values.len() == count
        && values
            .iter()
            .all(|(presence, _)| presence == Presence::Always)
}
