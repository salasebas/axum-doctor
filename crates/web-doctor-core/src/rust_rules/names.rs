use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprCall, Generics, Item, Path, Type, UseTree};

use super::is_test_only;

#[derive(Default)]
pub(super) struct Names {
    scopes: Vec<Scope>,
}

#[derive(Default)]
struct Scope {
    names: BTreeMap<String, Target>,
    globs: Vec<Vec<String>>,
    values: BTreeSet<String>,
    macros: BTreeSet<String>,
}

#[derive(Clone, PartialEq, Eq)]
enum Target {
    Path(Vec<String>),
    LocalOrAmbiguous,
}

impl Names {
    pub(super) fn module<'a>(items: impl IntoIterator<Item = &'a Item>) -> Self {
        let mut names = Self::default();
        names.enter_block(items);
        names
    }

    pub(super) fn child_module(&self, items: &[Item]) -> Self {
        let mut child = Self::module(items);
        if let (Some(parent), Some(scope)) = (self.scopes.last(), child.scopes.last_mut()) {
            scope.macros.clone_from(&parent.macros);
        }
        child
    }

    pub(super) fn enter_block<'a>(&mut self, items: impl IntoIterator<Item = &'a Item>) {
        let mut scope = Scope::default();
        for item in items {
            scope.declare(item);
        }
        self.scopes.push(scope);
    }

    pub(super) fn enter_generics(&mut self, generics: &Generics) {
        let mut scope = Scope::default();
        for parameter in generics.type_params() {
            scope.insert(parameter.ident.to_string(), Target::LocalOrAmbiguous);
        }
        self.scopes.push(scope);
    }

    pub(super) fn leave(&mut self) {
        self.scopes.pop();
    }

    pub(super) fn bind(&mut self, pattern: &syn::Pat) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.visit_pat(pattern);
        }
    }

    pub(super) fn declare_macro(&mut self, item: &syn::ItemMacro) {
        if let (Some(scope), Some(ident)) = (self.scopes.last_mut(), &item.ident) {
            if item.mac.path.is_ident("macro_rules") && !is_test_only(&item.attrs) {
                scope.macros.insert(ident.to_string());
            }
        }
    }

    pub(super) fn shadows_macro(&self, name: &str) -> bool {
        self.scopes.iter().any(|scope| scope.macros.contains(name))
    }

    pub(super) fn resolve_call(&self, call: &ExprCall) -> Option<(Vec<String>, Span)> {
        let mut callee = call.func.as_ref();
        while let Expr::Paren(paren) = callee {
            callee = &paren.expr;
        }
        let Expr::Path(function) = callee else {
            return None;
        };
        if function.qself.is_some() {
            return None;
        }
        if let Some(ident) = function.path.get_ident() {
            let name = ident.to_string();
            for scope in self.scopes.iter().rev() {
                if scope.values.contains(&name) {
                    return None;
                }
                if scope.names.contains_key(&name) {
                    break;
                }
            }
        }
        Some((self.resolve(&function.path)?, function.path.span()))
    }

    pub(super) fn resolve(&self, path: &Path) -> Option<Vec<String>> {
        let mut segments = path_segments(path);
        if path.leading_colon.is_some() {
            return Some(segments);
        }
        let mut visible = self.scopes.len();
        for _ in 0..8 {
            let first = segments.first()?.clone();
            let Some((depth, target)) = self.lookup(&first, visible) else {
                return Some(segments);
            };
            let Target::Path(mut target) = target else {
                return None;
            };
            visible = depth + 1;
            let names_external_crate = target.first() == Some(&first);
            target.extend(segments.drain(1..));
            segments = target;
            if names_external_crate {
                return Some(segments);
            }
        }
        None
    }

    fn lookup(&self, name: &str, visible: usize) -> Option<(usize, Target)> {
        let mut scopes = self.scopes[..visible].iter().enumerate().rev();
        scopes.find_map(|(depth, scope)| {
            let target = scope
                .names
                .get(name)
                .cloned()
                .or_else(|| scope.glob_target(name))?;
            Some((depth, target))
        })
    }
}

impl<'ast> Visit<'ast> for Scope {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.values.insert(pat.ident.to_string());
        syn::visit::visit_pat_ident(self, pat);
    }
}

impl Scope {
    fn glob_target(&self, name: &str) -> Option<Target> {
        let mut target = None;
        for glob in &self.globs {
            let module = glob.iter().map(String::as_str).collect::<Vec<_>>();
            let mut path = match (module.as_slice(), name) {
                (["reqwest"] | ["reqwest", "blocking"], "Client" | "ClientBuilder")
                | (["std", "env"], "var" | "var_os" | "vars" | "vars_os") => glob.clone(),
                _ => match sqlx_type(&module, name) {
                    Some(SqlxType::Pool) => vec!["sqlx".into()],
                    Some(SqlxType::PoolOptions) => glob.clone(),
                    None => continue,
                },
            };
            path.push(name.into());
            let candidate = Target::Path(path);
            if target
                .as_ref()
                .is_some_and(|existing| *existing != candidate)
            {
                return Some(Target::LocalOrAmbiguous);
            }
            target = Some(candidate);
        }
        target
    }

    fn declare(&mut self, item: &Item) {
        let (attrs, name, target) = match item {
            Item::Fn(item) => {
                if !is_test_only(&item.attrs) {
                    self.values.insert(item.sig.ident.to_string());
                }
                return;
            }
            Item::Use(item) => {
                if !is_test_only(&item.attrs) {
                    self.import(&item.tree, &mut Vec::new());
                }
                return;
            }
            Item::Type(item) => {
                let target = match item.ty.as_ref() {
                    Type::Path(ty) if ty.qself.is_none() => Target::Path(path_segments(&ty.path)),
                    _ => Target::LocalOrAmbiguous,
                };
                (&item.attrs, &item.ident, target)
            }
            Item::Struct(item) => (&item.attrs, &item.ident, Target::LocalOrAmbiguous),
            Item::Enum(item) => (&item.attrs, &item.ident, Target::LocalOrAmbiguous),
            Item::Union(item) => (&item.attrs, &item.ident, Target::LocalOrAmbiguous),
            Item::Trait(item) => (&item.attrs, &item.ident, Target::LocalOrAmbiguous),
            Item::Mod(item) => (&item.attrs, &item.ident, Target::LocalOrAmbiguous),
            _ => return,
        };
        if !is_test_only(attrs) {
            self.insert(name.to_string(), target);
        }
    }

    fn import(&mut self, tree: &UseTree, prefix: &mut Vec<String>) {
        let (ident, alias) = match tree {
            UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.import(&path.tree, prefix);
                prefix.pop();
                return;
            }
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.import(tree, prefix);
                }
                return;
            }
            UseTree::Glob(_) => {
                self.globs.push(prefix.clone());
                return;
            }
            UseTree::Name(name) => (&name.ident, None),
            UseTree::Rename(rename) => (&rename.ident, Some(&rename.rename)),
        };
        let mut target = prefix.clone();
        if ident != "self" {
            target.push(ident.to_string());
        }
        if let Some(name) = alias.map(ToString::to_string).or(target.last().cloned()) {
            self.insert(name, Target::Path(target));
        }
    }

    fn insert(&mut self, name: String, target: Target) {
        self.names
            .entry(name)
            .and_modify(|current| {
                if *current != target {
                    *current = Target::LocalOrAmbiguous;
                }
            })
            .or_insert(target);
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum SqlxType {
    Pool,
    PoolOptions,
}

pub(super) fn sqlx_type(module: &[&str], name: &str) -> Option<SqlxType> {
    match (module, name) {
        (["sqlx"], "Pool" | "PgPool" | "MySqlPool" | "SqlitePool" | "AnyPool")
        | (["sqlx", "pool"], "Pool")
        | (["sqlx", "postgres"], "PgPool")
        | (["sqlx", "mysql"], "MySqlPool")
        | (["sqlx", "sqlite"], "SqlitePool") => Some(SqlxType::Pool),
        (["sqlx", "pool"], "PoolOptions")
        | (["sqlx", "postgres"], "PgPoolOptions")
        | (["sqlx", "mysql"], "MySqlPoolOptions")
        | (["sqlx", "sqlite"], "SqlitePoolOptions")
        | (["sqlx", "any"], "AnyPoolOptions") => Some(SqlxType::PoolOptions),
        _ => None,
    }
}

fn path_segments(path: &Path) -> Vec<String> {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect()
}
