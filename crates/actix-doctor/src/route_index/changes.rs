use std::collections::BTreeSet;

use syn::visit::{self, Visit};
use syn::{
    Arm, BinOp, Block, Expr, ExprAssign, ExprAsync, ExprClosure, ExprForLoop, ExprIf, ExprLet,
    ExprMethodCall, ExprWhile, Ident, Item, Local, Macro, Pat, PatIdent,
};

use super::models::{macro_model, only_reads, MacroArguments, MacroModel, TokenEffects};

#[derive(Default)]
pub(super) struct Changes {
    pub(super) replaced: BTreeSet<String>,
    pub(super) pushed: BTreeSet<String>,
    pub(super) extended: BTreeSet<String>,
    pub(super) called: BTreeSet<(String, String)>,
    pub(super) used: BTreeSet<String>,
    pub(super) moved: BTreeSet<String>,
    locals: Vec<String>,
    own: Option<String>,
}

impl Changes {
    pub(super) fn in_expression(expr: &Expr) -> Self {
        let mut changes = Self::default();
        changes.visit_expr(expr);
        changes
    }

    pub(super) fn in_body(pat: &Pat, body: &Block) -> Self {
        let mut changes = Self::default();
        changes.declare(pat);
        changes.visit_block(body);
        changes
    }

    pub(super) fn names(&self) -> BTreeSet<&String> {
        let called = self.called.iter().map(|(name, _)| name);
        let changed = self.replaced.iter().chain(&self.pushed);
        changed.chain(&self.extended).chain(called).collect()
    }

    pub(super) fn only_adds(&self, name: &String) -> bool {
        !self.replaced.contains(name)
            && !self.used.contains(name)
            && !self.called.iter().any(|(called, _)| called == name)
    }

    fn outer(&self, name: Option<String>) -> Option<String> {
        name.filter(|name| !self.locals.contains(name))
    }

    fn replace(&mut self, name: Option<String>) {
        self.replaced.extend(self.outer(name));
    }

    fn use_variable(&mut self, name: Option<String>, is_moved: bool) {
        let Some(name) = self.outer(name) else {
            return;
        };
        if is_moved {
            self.moved.insert(name.clone());
        }
        if self.own.as_ref() != Some(&name) {
            self.used.insert(name);
        }
    }

    fn declare(&mut self, pat: &Pat) {
        let names = identifiers_of(pat).into_iter();
        self.locals.extend(names.map(|name| name.to_string()));
    }

    fn match_on(&mut self, place: &Expr, pat: &Pat) {
        if borrows_mutably(pat) {
            self.replace(variable_of(place));
        }
    }

    fn matched(&mut self, place: &Expr, is_bound: bool) {
        match plain_variable(place) {
            Some(name) if !is_bound => self.use_variable(Some(name), false),
            _ => self.visit_expr(place),
        }
    }

    fn inside(&mut self, visit: impl FnOnce(&mut Self)) {
        let count = self.locals.len();
        visit(self);
        self.locals.truncate(count);
    }
}

impl<'ast> Visit<'ast> for Changes {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Binary(node) if is_assignment(&node.op) => self.replace(variable_of(&node.left)),
            Expr::Reference(node) if node.mutability.is_some() => {
                self.replace(variable_of(&node.expr));
            }
            Expr::Reference(node) => {
                if let Some(name) = plain_variable(&node.expr) {
                    return self.use_variable(Some(name), false);
                }
            }
            Expr::RawAddr(node) => self.replace(variable_of(&node.expr)),
            Expr::Path(_) => return self.use_variable(plain_variable(expr), true),
            _ => {}
        }
        visit::visit_expr(self, expr);
    }

    fn visit_expr_assign(&mut self, node: &'ast ExprAssign) {
        let name = self.outer(plain_variable(&node.left));
        match name {
            Some(name) if !leaves(&node.right) => {
                self.extended.insert(name.clone());
                let outer = self.own.replace(name);
                self.visit_expr(&node.right);
                self.own = outer;
            }
            _ => {
                self.visit_expr(&node.right);
                for name in assigned_variables(&node.left) {
                    self.replace(Some(name));
                }
                self.visit_expr(&node.left);
            }
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let method = call.method.to_string();
        match plain_variable(&call.receiver) {
            Some(name) => match method.as_str() {
                "push" => self.pushed.extend(self.outer(Some(name))),
                "is_empty" | "len" => {}
                method => {
                    self.use_variable(Some(name.clone()), !super::models::borrows(method));
                    if !only_reads(method) && self.own.as_ref() != Some(&name) {
                        let name = self.outer(Some(name));
                        self.called
                            .extend(name.map(|name| (name, method.to_owned())));
                    }
                }
            },
            None => {
                if !only_reads(&method) {
                    self.replace(variable_of(&call.receiver));
                }
                self.visit_expr(&call.receiver);
            }
        }
        for argument in &call.args {
            self.visit_expr(argument);
        }
    }

    fn visit_expr_closure(&mut self, node: &'ast ExprClosure) {
        self.inside(|changes| {
            for pat in &node.inputs {
                changes.declare(pat);
            }
            changes.visit_expr(&node.body);
        });
    }

    fn visit_expr_async(&mut self, node: &'ast ExprAsync) {
        self.visit_block(&node.block);
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.inside(|changes| visit::visit_block(changes, block));
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init {
            self.matched(&init.expr, binds_names(&local.pat));
            self.match_on(&init.expr, &local.pat);
            if let Some((_, otherwise)) = &init.diverge {
                self.visit_expr(otherwise);
            }
        }
        self.declare(&local.pat);
    }

    fn visit_expr_let(&mut self, node: &'ast ExprLet) {
        self.matched(&node.expr, binds_names(&node.pat));
        self.match_on(&node.expr, &node.pat);
        self.declare(&node.pat);
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        self.inside(|changes| {
            changes.visit_expr(&node.cond);
            changes.visit_block(&node.then_branch);
        });
        if let Some((_, otherwise)) = &node.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_while(&mut self, node: &'ast ExprWhile) {
        self.inside(|changes| {
            changes.visit_expr(&node.cond);
            changes.visit_block(&node.body);
        });
    }

    fn visit_expr_for_loop(&mut self, node: &'ast ExprForLoop) {
        self.visit_expr(&node.expr);
        self.inside(|changes| {
            changes.match_on(&node.expr, &node.pat);
            changes.declare(&node.pat);
            changes.visit_block(&node.body);
        });
    }

    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        let is_bound = node.arms.iter().any(|arm| binds_names(&arm.pat));
        self.matched(&node.expr, is_bound);
        for arm in &node.arms {
            self.match_on(&node.expr, &arm.pat);
            self.visit_arm(arm);
        }
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.inside(|changes| {
            changes.declare(&arm.pat);
            if let Some((_, guard)) = &arm.guard {
                changes.visit_expr(guard);
            }
            changes.visit_expr(&arm.body);
        });
    }

    fn visit_macro(&mut self, call: &'ast Macro) {
        let model = macro_model(call);
        let arguments = match model {
            Some(MacroModel::Constant) => return,
            Some(_) => MacroArguments::of(call),
            None => MacroArguments {
                rest: call.tokens.clone(),
                ..MacroArguments::default()
            },
        };
        for expr in &arguments.expressions {
            if model == Some(MacroModel::List) || plain_variable(expr).is_none() {
                self.visit_expr(expr);
            }
        }
        for name in TokenEffects::of(arguments.rest).names {
            self.use_variable(Some(name.clone()), true);
            self.replace(Some(name));
        }
        for name in arguments.assigned {
            self.replace(Some(name));
        }
    }
}

fn leaves(expr: &Expr) -> bool {
    struct Jumps(bool);

    impl<'ast> Visit<'ast> for Jumps {
        fn visit_item(&mut self, _: &'ast Item) {}
        fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}
        fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

        fn visit_expr(&mut self, expr: &'ast Expr) {
            self.0 |= matches!(expr, Expr::Return(_) | Expr::Break(_) | Expr::Continue(_));
            visit::visit_expr(self, expr);
        }

        fn visit_macro(&mut self, call: &'ast Macro) {
            let effects = TokenEffects::of(call.tokens.clone());
            self.0 |= macro_model(call).is_none() || effects.may_return || effects.may_break;
        }
    }

    let mut jumps = Jumps(false);
    jumps.visit_expr(expr);
    jumps.0
}

pub(super) fn identifiers_of(pat: &Pat) -> Vec<Ident> {
    struct Names(Vec<Ident>);

    impl<'ast> Visit<'ast> for Names {
        fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
            if is_binding(pat) {
                self.0.push(pat.ident.clone());
            }
            visit::visit_pat_ident(self, pat);
        }

        fn visit_expr(&mut self, _: &'ast Expr) {}
    }

    let mut names = Names(Vec::new());
    names.visit_pat(pat);
    names.0
}

pub(super) fn binds_names(pat: &Pat) -> bool {
    !identifiers_of(pat).is_empty()
}

/// A name such as `None` or `MAX` in a pattern is a constant, as Rust warns about such variables.
pub(super) fn is_binding(pat: &PatIdent) -> bool {
    let starts_like_a_constant = |name: String| name.starts_with(char::is_uppercase);
    pat.by_ref.is_some()
        || pat.mutability.is_some()
        || pat.subpat.is_some()
        || !starts_like_a_constant(pat.ident.to_string())
}

pub(super) fn borrows_mutably(pat: &Pat) -> bool {
    struct Borrows(bool);

    impl<'ast> Visit<'ast> for Borrows {
        fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
            self.0 |= pat.by_ref.is_some() && pat.mutability.is_some();
            visit::visit_pat_ident(self, pat);
        }
    }

    let mut borrows = Borrows(false);
    borrows.visit_pat(pat);
    borrows.0
}

pub(super) fn variable_of(place: &Expr) -> Option<String> {
    match place {
        Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
        Expr::Field(node) => variable_of(&node.base),
        Expr::Group(node) => variable_of(&node.expr),
        Expr::Index(node) => variable_of(&node.expr),
        Expr::Paren(node) => variable_of(&node.expr),
        Expr::Reference(node) => variable_of(&node.expr),
        Expr::Unary(node) => variable_of(&node.expr),
        _ => None,
    }
}

pub(super) fn plain_variable(place: &Expr) -> Option<String> {
    match place {
        Expr::Path(path) if path.qself.is_none() => path.path.get_ident().map(ToString::to_string),
        Expr::Group(node) => plain_variable(&node.expr),
        Expr::Paren(node) => plain_variable(&node.expr),
        _ => None,
    }
}

pub(super) fn assigned_variables(place: &Expr) -> Vec<String> {
    let all =
        |places: &mut dyn Iterator<Item = &Expr>| places.flat_map(assigned_variables).collect();
    match place {
        Expr::Array(node) => all(&mut node.elems.iter()),
        Expr::Call(node) => all(&mut node.args.iter()),
        Expr::Group(node) => assigned_variables(&node.expr),
        Expr::Paren(node) => assigned_variables(&node.expr),
        Expr::Struct(node) => all(&mut node.fields.iter().map(|field| &field.expr)),
        Expr::Tuple(node) => all(&mut node.elems.iter()),
        place => variable_of(place).into_iter().collect(),
    }
}

pub(super) fn is_assignment(operator: &BinOp) -> bool {
    matches!(
        operator,
        BinOp::AddAssign(_)
            | BinOp::SubAssign(_)
            | BinOp::MulAssign(_)
            | BinOp::DivAssign(_)
            | BinOp::RemAssign(_)
            | BinOp::BitXorAssign(_)
            | BinOp::BitAndAssign(_)
            | BinOp::BitOrAssign(_)
            | BinOp::ShlAssign(_)
            | BinOp::ShrAssign(_)
    )
}
