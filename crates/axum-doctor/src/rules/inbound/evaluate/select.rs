use syn::parse::{Parse, ParseStream};
use syn::{Expr, Ident, Macro, Pat, Token};
use web_doctor_engine::resolution::last_segment;

use super::super::value::Value;
use super::{Branch, BranchBody, Evaluator, Scope};

impl Evaluator<'_> {
    pub(super) fn select(&mut self, item: &Macro) -> bool {
        if last_segment(&item.path) != "select" {
            return false;
        }
        let Ok(select) = item.parse_body::<Select>() else {
            return false;
        };
        let mut bindings = Vec::new();
        for branch in &select.branches {
            bindings.push(match &branch.future {
                Some((pattern, future)) => {
                    let value = self.eval(future);
                    let value = self.awaited(value);
                    self.discard(value);
                    self.bindings(|select| select.bind(pattern, Value::Opaque))
                }
                None => Scope::new(),
            });
        }
        let branches = select
            .branches
            .iter()
            .zip(bindings)
            .map(|(branch, bindings)| Branch {
                bindings,
                body: BranchBody::Expr(&branch.handler),
            })
            .collect::<Vec<_>>();
        self.branches(branches);
        true
    }
}

struct Select {
    branches: Vec<SelectBranch>,
}

struct SelectBranch {
    future: Option<(Pat, Expr)>,
    handler: Expr,
}

impl Parse for Select {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(Ident) && input.peek2(Token![;]) {
            input.parse::<Ident>()?;
            input.parse::<Token![;]>()?;
        }
        let mut branches = Vec::new();
        while !input.is_empty() {
            branches.push(input.parse()?);
        }
        Ok(Self { branches })
    }
}

impl Parse for SelectBranch {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let future = if input.parse::<Option<Token![else]>>()?.is_some() {
            None
        } else {
            let pat = Pat::parse_multi_with_leading_vert(input)?;
            input.parse::<Token![=]>()?;
            let future = input.parse()?;
            if input.parse::<Option<Token![,]>>()?.is_some() {
                input.parse::<Token![if]>()?;
                input.parse::<Expr>()?;
            }
            Some((pat, future))
        };
        input.parse::<Token![=>]>()?;
        let handler = Expr::parse_with_earlier_boundary_rule(input)?;
        input.parse::<Option<Token![,]>>()?;
        Ok(Self { future, handler })
    }
}
