//! Finds what a path names, through imports, globs and re-exports of any module.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use syn::{Expr, ImplItem, Item, Type};
use web_doctor_core::rust_rules::is_test_only;
use web_doctor_engine::model::{SourceFile, SourceTarget, UseImport};
use web_doctor_engine::resolution::{last_segment, ABSOLUTE};

const MAX_IMPORTS: usize = 16;

#[derive(Debug, Clone, Copy)]
pub(super) struct Place<'a> {
    pub(super) target: &'a SourceTarget,
    pub(super) module: &'a [String],
}

/// What a path can stand for.
#[derive(Debug, Clone, Copy)]
pub(super) enum Name<'n, 'a> {
    /// The path of an item from the root of a crate that is not part of the scan.
    External(&'n [String]),
    /// The path of an item from a module of the workspace.
    Item(Place<'a>, &'n [String]),
}

#[derive(Default)]
struct Module<'a> {
    path: Vec<String>,
    imports: Vec<&'a UseImport>,
    constants: BTreeMap<String, Vec<&'a Expr>>,
    types: BTreeSet<String>,
    /// Whether a macro call stands in place of items, which can then have any name.
    has_generated_items: bool,
}

type Modules<'a> = HashMap<&'a SourceTarget, BTreeMap<Vec<String>, Module<'a>>>;

#[derive(Default)]
pub(super) struct Names<'a> {
    modules: Modules<'a>,
    libraries: BTreeMap<&'a str, Vec<&'a SourceTarget>>,
}

impl<'a> Names<'a> {
    pub(super) fn new(files: impl Iterator<Item = &'a SourceFile>) -> Self {
        let mut names = Self::default();
        for file in files {
            if let SourceTarget::Library { name, .. } = &file.target {
                let targets = names.libraries.entry(name).or_default();
                if !targets.contains(&&file.target) {
                    targets.push(&file.target);
                }
            }
            for import in file.uses.iter().filter(|import| !import.test_only) {
                names
                    .module(&file.target, &import.module_path)
                    .imports
                    .push(import);
            }
            if let Some(syntax) = file.parsed() {
                names.add_items(&file.target, &mut file.module_path.clone(), &syntax.items);
            }
        }
        names
    }

    fn module(&mut self, target: &'a SourceTarget, path: &[String]) -> &mut Module<'a> {
        self.modules
            .entry(target)
            .or_default()
            .entry(path.to_vec())
            .or_insert_with(|| Module {
                path: path.to_vec(),
                ..Module::default()
            })
    }

    fn add_items(&mut self, target: &'a SourceTarget, path: &mut Vec<String>, items: &'a [Item]) {
        let mut constants: Vec<(String, &'a Expr)> = Vec::new();
        let mut has_generated_items = false;
        let mut types = BTreeSet::new();
        for item in items {
            match item {
                Item::Macro(item) if item.ident.is_none() && !is_test_only(&item.attrs) => {
                    has_generated_items = true;
                }
                Item::Enum(item) => {
                    types.insert(item.ident.to_string());
                }
                Item::Struct(item) => {
                    types.insert(item.ident.to_string());
                }
                Item::Const(item) if !is_test_only(&item.attrs) => {
                    constants.push((item.ident.to_string(), &item.expr));
                }
                Item::Static(item) if !is_test_only(&item.attrs) => {
                    constants.push((item.ident.to_string(), &item.expr));
                }
                Item::Impl(item) if !is_test_only(&item.attrs) => {
                    let Type::Path(owner) = item.self_ty.as_ref() else {
                        continue;
                    };
                    let owner = last_segment(&owner.path);
                    for item in &item.items {
                        if let ImplItem::Const(item) = item {
                            constants.push((format!("{owner}::{}", item.ident), &item.expr));
                        }
                    }
                }
                Item::Mod(item) if !is_test_only(&item.attrs) => {
                    if let Some((_, items)) = &item.content {
                        path.push(item.ident.to_string());
                        self.add_items(target, path, items);
                        path.pop();
                    }
                }
                _ => {}
            }
        }
        let module = self.module(target, path);
        module.has_generated_items |= has_generated_items;
        module.types.extend(types);
        for (name, value) in constants {
            module.constants.entry(name).or_default().push(value);
        }
    }

    /// Tries every meaning of `path` until `accept` takes one.
    pub(super) fn find<T>(
        &self,
        place: Place<'_>,
        path: &[String],
        accept: &mut dyn FnMut(Name<'_, '_>) -> Option<T>,
    ) -> Option<T> {
        Search {
            names: self,
            accept,
            seen: Vec::new(),
        }
        .walk(place, path, None, MAX_IMPORTS)
    }

    /// Whether a macro may have made the item that no source file declares.
    pub(super) fn may_be_generated(&self, place: Place<'_>, name: &str) -> bool {
        self.modules
            .get(place.target)
            .and_then(|modules| modules.get(place.module))
            .is_some_and(|module| module.has_generated_items && !module.types.contains(name))
    }

    /// The values that the constant at `path` can have, with the module that declares it.
    pub(super) fn constant(
        &self,
        place: Place<'_>,
        path: &[String],
    ) -> Option<(SourceTarget, Vec<String>, &[&'a Expr])> {
        self.find(place, path, &mut |name| {
            let Name::Item(place, path) = name else {
                return None;
            };
            let module = self.modules.get(place.target)?.get(place.module)?;
            let values = module.constants.get(&path.join("::"))?;
            Some((
                place.target.clone(),
                place.module.to_vec(),
                values.as_slice(),
            ))
        })
    }
}

struct Search<'s, 'a, T> {
    names: &'s Names<'a>,
    accept: &'s mut dyn FnMut(Name<'_, '_>) -> Option<T>,
    seen: Vec<(*const Module<'a>, Vec<String>)>,
}

impl<T> Search<'_, '_, T> {
    fn walk(
        &mut self,
        place: Place<'_>,
        path: &[String],
        through: Option<&UseImport>,
        remaining: usize,
    ) -> Option<T> {
        let (first, rest) = path.split_first()?;
        let remaining = remaining.checked_sub(1)?;
        let at = |module| Place { module, ..place };
        match first.as_str() {
            ABSOLUTE => return self.crate_item(rest, remaining),
            "crate" => return self.walk(at(&[]), rest, None, remaining),
            "self" => return self.walk(place, rest, through, remaining),
            "super" => {
                let (_, parent) = place.module.split_last()?;
                return self.walk(at(parent), rest, None, remaining);
            }
            _ => {}
        }
        let names = self.names;
        let modules = names.modules.get(place.target);
        let Some(module) = modules.and_then(|modules| modules.get(place.module)) else {
            return self.crate_item(path, remaining);
        };
        let key: (*const Module<'_>, _) = (module, path.to_vec());
        if self.seen.contains(&key) {
            return None;
        }
        self.seen.push(key);

        let is_other = |import: &UseImport| !through.is_some_and(|other| other == import);
        for import in &module.imports {
            if !import.is_glob && import.alias == *first && is_other(import) {
                let target = [target_of(import).as_slice(), rest].concat();
                let found = self.walk(place, &target, Some(import), remaining);
                if found.is_some() {
                    return found;
                }
            }
        }
        if !rest.is_empty() {
            let child = [module.path.as_slice(), std::slice::from_ref(first)].concat();
            if modules.is_some_and(|modules| modules.contains_key(&child)) {
                let found = self.walk(at(&child), rest, None, remaining);
                if found.is_some() {
                    return found;
                }
            }
        }
        let found = (self.accept)(Name::Item(place, path));
        if found.is_some() {
            return found;
        }
        let is_import_target = through.is_some();
        if is_import_target {
            return self.crate_item(path, remaining);
        }
        for import in &module.imports {
            if import.is_glob {
                let target = [target_of(import).as_slice(), path].concat();
                let found = self.walk(place, &target, Some(import), remaining);
                if found.is_some() {
                    return found;
                }
            }
        }
        self.crate_item(path, remaining)
    }

    fn crate_item(&mut self, path: &[String], remaining: usize) -> Option<T> {
        let (first, rest) = path.split_first()?;
        if let Some([target]) = self.names.libraries.get(first.as_str()).map(Vec::as_slice) {
            let root = Place {
                target,
                module: &[],
            };
            let found = self.walk(root, rest, None, remaining);
            if found.is_some() {
                return found;
            }
        }
        (self.accept)(Name::External(path))
    }
}

fn target_of(import: &UseImport) -> Vec<String> {
    let mut target = import.target.clone();
    if import.is_absolute {
        target.insert(0, ABSOLUTE.to_owned());
    }
    target
}
