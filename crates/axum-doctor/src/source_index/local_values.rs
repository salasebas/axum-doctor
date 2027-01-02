use std::collections::BTreeMap;

use syn::{Expr, Ident, Pat};

use super::ungrouped_expression;

#[derive(Clone)]
pub(crate) struct LocalValues<T = usize>(BTreeMap<String, Option<T>>);

impl<T> Default for LocalValues<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T: Copy> LocalValues<T> {
    pub(crate) fn bind(&mut self, pat: &Pat, value: Option<T>) {
        match pat {
            Pat::Ident(pat) => {
                self.0.insert(pat.ident.to_string(), value);
                if let Some((_, subpat)) = &pat.subpat {
                    self.bind(subpat, None);
                }
            }
            Pat::Type(pat) => self.bind(&pat.pat, value),
            Pat::Paren(pat) => self.bind(&pat.pat, value),
            Pat::Reference(pat) => self.bind(&pat.pat, None),
            Pat::Tuple(pat) => pat.elems.iter().for_each(|pat| self.bind(pat, None)),
            Pat::TupleStruct(pat) => pat.elems.iter().for_each(|pat| self.bind(pat, None)),
            Pat::Slice(pat) => pat.elems.iter().for_each(|pat| self.bind(pat, None)),
            Pat::Struct(pat) => pat
                .fields
                .iter()
                .for_each(|field| self.bind(&field.pat, None)),
            Pat::Or(pat) => pat.cases.iter().for_each(|pat| self.bind(pat, None)),
            _ => {}
        }
    }

    pub(crate) fn get(&self, expr: &Expr) -> Option<T> {
        self.0
            .get(&local_name(expr)?.to_string())
            .copied()
            .flatten()
    }

    pub(crate) fn shadows(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

fn local_name(expr: &Expr) -> Option<&Ident> {
    let Expr::Path(path) = ungrouped_expression(expr) else {
        return None;
    };
    path.path.get_ident()
}
