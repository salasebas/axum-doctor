use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use syn::{Expr, Field, GenericArgument, ImplItem, Member, PathArguments, ReturnType, Type};
use web_doctor_core::rust_rules::{is_conditional, is_test_only};
use web_doctor_engine::functions::Function;
use web_doctor_engine::resolution::rooted_segments;

use super::names::{FunctionIds, ItemKind, Name, Names, Namespace, ScopeId};

const MAX_ALIASES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum TypeKey {
    Item(ScopeId, String),
    External(Vec<String>),
}

pub(super) type Constant<'a> = (ScopeId, &'a Expr);

#[derive(Default)]
struct Members<'a> {
    functions: HashMap<String, Vec<usize>>,
    conditional: HashSet<usize>,
    constants: HashMap<String, Vec<Constant<'a>>>,
    traits: Vec<Rc<TypeKey>>,
}

#[derive(Default)]
pub(super) struct Types<'a> {
    members: HashMap<Rc<TypeKey>, Members<'a>>,
    owners: HashMap<usize, Rc<TypeKey>>,
}

impl<'a> Types<'a> {
    pub(super) fn new(names: &Names<'a>, ids: &FunctionIds, functions: &[Function<'_>]) -> Self {
        let mut types = Self::default();
        for implementation in &names.implementations {
            let Type::Path(owner) = implementation.syntax.self_ty.as_ref() else {
                continue;
            };
            let scope = implementation.scope;
            let Some(owner) = named(names, scope, &rooted_segments(&owner.path)) else {
                continue;
            };
            let members = types.members.entry(Rc::clone(&owner)).or_default();
            for item in &implementation.syntax.items {
                match item {
                    ImplItem::Fn(method) if !is_test_only(&method.attrs) => {
                        if let Some(id) = ids.get(implementation.file, &method.block) {
                            let name = method.sig.ident.to_string();
                            members.functions.entry(name).or_default().push(id);
                            types.owners.insert(id, Rc::clone(&owner));
                            if is_conditional(&method.attrs)
                                || is_conditional(&implementation.syntax.attrs)
                            {
                                members.conditional.insert(id);
                            }
                        }
                    }
                    ImplItem::Const(item) if !is_test_only(&item.attrs) => {
                        let name = item.ident.to_string();
                        let constants = members.constants.entry(name).or_default();
                        constants.push((scope, &item.expr));
                    }
                    _ => {}
                }
            }
            if let Some((_, path, _)) = &implementation.syntax.trait_ {
                members
                    .traits
                    .extend(named(names, scope, &rooted_segments(path)));
            }
        }
        for (id, function) in functions.iter().enumerate() {
            let Some(owner) = function
                .owner
                .as_ref()
                .filter(|_| function.is_trait_default)
            else {
                continue;
            };
            let position = function.signature.ident.span().start();
            let scope = names.scope_at(function.file, &function.module, position);
            let owner = scope.and_then(|scope| named(names, scope, std::slice::from_ref(owner)));
            if let Some(owner) = owner {
                let members = types.members.entry(Rc::clone(&owner)).or_default();
                let name = function.signature.ident.to_string();
                members.functions.entry(name).or_default().push(id);
                types.owners.insert(id, owner);
            }
        }
        types
    }

    pub(super) fn owner(&self, function: usize) -> Option<&Rc<TypeKey>> {
        self.owners.get(&function)
    }

    pub(super) fn functions(&self, names: &Names<'_>, key: &TypeKey, name: &str) -> Vec<usize> {
        let Some(members) = self.members.get(key) else {
            return Vec::new();
        };
        if is_trait(names, key) {
            return Vec::new();
        }
        self.functions_or_defaults(members, name)
    }

    fn functions_or_defaults(&self, members: &Members<'_>, name: &str) -> Vec<usize> {
        let mut found = members.functions.get(name).cloned().unwrap_or_default();
        if found.iter().any(|id| !members.conditional.contains(id)) {
            return found;
        }
        let defaults = members
            .traits
            .iter()
            .filter_map(|key| self.members.get(key)?.functions.get(name));
        found.extend(defaults.flatten());
        found
    }

    pub(super) fn functions_of_external(&self, ty: &str, name: &str) -> Vec<usize> {
        let members = self.members.iter().filter(|(key, _)| match key.as_ref() {
            TypeKey::External(path) => {
                path.last().is_some_and(|last| last == ty)
                    && path.first().is_some_and(|root| root.contains("actix"))
            }
            TypeKey::Item(..) => false,
        });
        members
            .flat_map(|(_, members)| self.functions_or_defaults(members, name))
            .collect()
    }

    pub(super) fn constants(&self, key: &TypeKey, name: &str) -> &[Constant<'a>] {
        let members = self.members.get(key);
        members
            .and_then(|members| members.constants.get(name))
            .map_or(&[], Vec::as_slice)
    }
}

pub(super) fn is_trait(names: &Names<'_>, key: &TypeKey) -> bool {
    match key {
        TypeKey::Item(scope, name) => names
            .scope(*scope)
            .items(name)
            .any(|item| matches!(item, ItemKind::Trait)),
        TypeKey::External(_) => false,
    }
}

pub(super) fn named(names: &Names<'_>, scope: ScopeId, path: &[String]) -> Option<Rc<TypeKey>> {
    named_through(names, scope, path, MAX_ALIASES)
}

fn named_through(
    names: &Names<'_>,
    scope: ScopeId,
    path: &[String],
    aliases: usize,
) -> Option<Rc<TypeKey>> {
    let meanings = names.resolve(scope, path, Namespace::Type);
    let mut items = meanings.names.iter().filter_map(|name| match name {
        Name::Item(scope, path) => Some((*scope, path)),
        _ => None,
    });
    if let Some((scope, path)) = items.next() {
        let ([name], None) = (path.as_slice(), items.next()) else {
            return None;
        };
        let aliases = aliases.checked_sub(1)?;
        let found = names.scope(scope).items(name).map(|item| match item {
            ItemKind::Alias(Type::Path(alias)) => {
                let path = rooted_segments(&alias.path);
                named_through(names, scope, &path, aliases)
            }
            ItemKind::Alias(_) => None,
            _ => Some(Rc::new(TypeKey::Item(scope, name.clone()))),
        });
        return only(found);
    }
    match meanings.names.as_slice() {
        [name] => Some(Rc::new(TypeKey::External(name.external()?.to_vec()))),
        _ => None,
    }
}

pub(super) fn written(
    names: &Names<'_>,
    scope: ScopeId,
    owner: Option<&Rc<TypeKey>>,
    ty: &Type,
) -> Option<Rc<TypeKey>> {
    const TRANSPARENT: [&str; 6] = ["Arc", "Box", "Data", "Option", "Rc", "Result"];
    match ty {
        Type::Reference(ty) => written(names, scope, owner, &ty.elem),
        Type::Paren(ty) => written(names, scope, owner, &ty.elem),
        Type::Group(ty) => written(names, scope, owner, &ty.elem),
        Type::Path(ty) if ty.qself.is_none() => {
            let last = ty.path.segments.last()?;
            if last.ident == "Self" {
                return owner.cloned();
            }
            if TRANSPARENT.iter().any(|name| last.ident == name) {
                let PathArguments::AngleBracketed(arguments) = &last.arguments else {
                    return None;
                };
                return arguments.args.iter().find_map(|argument| match argument {
                    GenericArgument::Type(ty) => written(names, scope, owner, ty),
                    _ => None,
                });
            }
            named(names, scope, &rooted_segments(&ty.path))
        }
        _ => None,
    }
}

pub(super) fn is_trait_object(ty: &Type) -> bool {
    match ty {
        Type::TraitObject(_) => true,
        Type::Reference(ty) => is_trait_object(&ty.elem),
        Type::Paren(ty) => is_trait_object(&ty.elem),
        Type::Group(ty) => is_trait_object(&ty.elem),
        Type::Path(ty) => ty
            .path
            .segments
            .iter()
            .any(|segment| match &segment.arguments {
                PathArguments::AngleBracketed(arguments) => arguments.args.iter().any(
                    |argument| matches!(argument, GenericArgument::Type(ty) if is_trait_object(ty)),
                ),
                _ => false,
            }),
        _ => false,
    }
}

pub(super) fn returned<'f>(function: &'f Function<'_>) -> Option<&'f Type> {
    match &function.signature.output {
        ReturnType::Type(_, ty) => Some(ty),
        ReturnType::Default => None,
    }
}

pub(super) fn only<T: PartialEq>(mut found: impl Iterator<Item = Option<T>>) -> Option<T> {
    let first = found.next()??;
    found
        .all(|other| other.as_ref() == Some(&first))
        .then_some(first)
}

pub(super) fn field_type(names: &Names<'_>, key: &TypeKey, member: &Member) -> Option<Rc<TypeKey>> {
    let TypeKey::Item(scope, name) = key else {
        return None;
    };
    let structs = names.scope(*scope).items(name).map(|item| match item {
        ItemKind::Struct(item) => {
            let is_same = |(place, field): &(usize, &Field)| match member {
                Member::Named(name) => field.ident.as_ref() == Some(name),
                Member::Unnamed(index) => *place == index.index as usize,
            };
            let is_numbered = matches!(member, Member::Unnamed(_));
            if is_numbered && item.fields.iter().any(|field| is_conditional(&field.attrs)) {
                return None;
            }
            let fields = item.fields.iter().enumerate().filter(is_same);
            only(fields.map(|(_, field)| written(names, *scope, None, &field.ty)))
        }
        _ => None,
    });
    only(structs)
}
