use std::collections::{BTreeMap, HashMap};

use camino::Utf8Path;

use crate::model::{Confidence, UseImport, Visibility};

use super::paths::ABSOLUTE;
use super::symbols::{FunctionSymbol, FunctionSymbolIndex, Module};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Namespace {
    Module,
    Function,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item<'a> {
    Module(Module),
    Function(&'a FunctionSymbol),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Binding<'a> {
    Unbound,
    Unresolved,
    Item(Item<'a>, Confidence),
}

impl Binding<'_> {
    fn or_conflict(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unbound, binding) | (binding, Self::Unbound) => binding,
            (Self::Item(left, confidence), Self::Item(right, other)) if left == right => {
                Self::Item(left, confidence.max(other))
            }
            _ => Self::Unresolved,
        }
    }

    fn at_most(self, limit: Confidence) -> Self {
        match self {
            Self::Item(item, confidence) => Self::Item(item, confidence.min(limit)),
            binding => binding,
        }
    }
}

type Lookup<'a> = (Module, &'a str, Namespace, Option<Module>);

pub(super) struct NameResolver<'a> {
    index: &'a FunctionSymbolIndex,
    bindings: HashMap<Lookup<'a>, Binding<'a>>,
}

impl<'a> NameResolver<'a> {
    pub(super) fn new(index: &'a FunctionSymbolIndex) -> Self {
        Self {
            index,
            bindings: HashMap::new(),
        }
    }

    pub(super) fn function(
        &mut self,
        module: Module,
        path: &'a [String],
    ) -> Option<(&'a FunctionSymbol, Confidence)> {
        match self.resolve(module, path, Namespace::Function) {
            Binding::Item(Item::Function(symbol), confidence) => Some((symbol, confidence)),
            _ => None,
        }
    }

    pub(super) fn module(&mut self, from: Module, path: &'a [String]) -> Option<Module> {
        match self.resolve(from, path, Namespace::Module) {
            Binding::Item(Item::Module(module), _) => Some(module),
            _ => None,
        }
    }

    pub(super) fn functions_from_globs(
        &mut self,
        module: Module,
        name: &'a str,
    ) -> Vec<(&'a FunctionSymbol, Confidence)> {
        let namespace = Namespace::Function;
        let declared = self.declared(module, name, namespace, Some(module));
        self.globbed(module, name, namespace, Some(module), &declared)
            .into_values()
            .filter_map(|binding| match binding {
                Binding::Item(Item::Function(symbol), confidence) => Some((symbol, confidence)),
                _ => None,
            })
            .collect()
    }

    fn resolve(&mut self, from: Module, path: &'a [String], namespace: Namespace) -> Binding<'a> {
        let mut module = from;
        let mut names = path;
        let is_absolute = path.first().is_some_and(|name| name == ABSOLUTE);
        if let ([_, name, rest @ ..], true) = (path, is_absolute) {
            let Some(root) = self.index.crate_root(from, name) else {
                return Binding::Unbound;
            };
            module = root;
            names = rest;
        }
        while let [keyword, rest @ ..] = names {
            module = match keyword.as_str() {
                "crate" => self.index.root(module),
                "self" => module,
                "super" => self.index.parent(module).unwrap_or(module),
                _ => break,
            };
            names = rest;
        }
        let is_bare = names.len() == path.len();
        let mut confidence = Confidence::High;
        for (index, name) in names.iter().enumerate() {
            let wanted = if index + 1 == names.len() {
                namespace
            } else {
                Namespace::Module
            };
            let mut binding = self.lookup(module, name, wanted, Some(from));
            if index == 0 && is_bare && binding == Binding::Unbound && wanted == Namespace::Module {
                if let Some(root) = self.index.crate_root(from, name) {
                    binding = Binding::Item(Item::Module(root), Confidence::High);
                }
            }
            match binding.at_most(confidence) {
                Binding::Item(Item::Module(next), next_confidence) => {
                    module = next;
                    confidence = next_confidence;
                }
                binding => return binding,
            }
        }
        match namespace {
            Namespace::Module => Binding::Item(Item::Module(module), confidence),
            Namespace::Function => Binding::Unbound,
        }
    }

    fn lookup(
        &mut self,
        owner: Module,
        name: &'a str,
        namespace: Namespace,
        viewer: Option<Module>,
    ) -> Binding<'a> {
        let key = (owner, name, namespace, viewer);
        if let Some(binding) = self.bindings.get(&key) {
            return *binding;
        }
        self.bindings.insert(key, Binding::Unbound);
        let mut files = self.declared(owner, name, namespace, viewer);
        files.extend(self.globbed(owner, name, namespace, viewer, &files));
        let (resolved, unresolved): (Vec<_>, Vec<_>) = files
            .into_values()
            .partition(|binding| matches!(binding, Binding::Item(..)));
        let candidates = if resolved.is_empty() {
            unresolved
        } else {
            resolved
        };
        let binding = candidates
            .into_iter()
            .fold(Binding::Unbound, Binding::or_conflict);
        self.bindings.insert(key, binding);
        binding
    }

    fn declared(
        &mut self,
        owner: Module,
        name: &'a str,
        namespace: Namespace,
        viewer: Option<Module>,
    ) -> BTreeMap<&'a Utf8Path, Binding<'a>> {
        let mut files = BTreeMap::new();
        let Some(scope) = self.index.scope(owner) else {
            return files;
        };
        let index = self.index;
        let mut declare = |file, visibility, binding| {
            let declared = files.entry(file).or_insert(Binding::Unbound);
            if index.is_visible(visibility, owner, viewer) {
                *declared = declared.or_conflict(binding);
            }
        };
        match namespace {
            Namespace::Function => {
                for symbol in self.index.functions(owner, name) {
                    let item = Binding::Item(Item::Function(symbol), Confidence::High);
                    declare(symbol.key.file.as_path(), &symbol.visibility, item);
                }
                for (file, constant) in scope.constants.get(name).into_iter().flatten() {
                    declare(file, &constant.visibility, Binding::Unresolved);
                }
            }
            Namespace::Module => {
                if let Some(module) = self.index.child(owner, name) {
                    let item = Binding::Item(Item::Module(module), Confidence::High);
                    let declarations = scope.modules.get(name);
                    if declarations.is_none() {
                        declare(Utf8Path::new(""), &Visibility::Public, item);
                    }
                    for (file, module) in declarations.into_iter().flatten() {
                        if !module.test_only {
                            declare(file, &module.visibility, item);
                        }
                    }
                }
            }
        }

        for (file, import) in scope.imports.get(name).into_iter().flatten() {
            if namespace == Namespace::Function && import.type_only {
                continue;
            }
            let binding = match self.resolve(owner, &import.target, namespace) {
                Binding::Unbound if self.names_only_the_other(owner, import, namespace) => continue,
                Binding::Unbound => Binding::Unresolved,
                binding => binding,
            };
            let declared = files.entry(file.as_path()).or_insert(Binding::Unbound);
            if self.is_importable(import, owner, viewer) {
                *declared = declared.or_conflict(binding);
            }
        }
        files
    }

    fn names_only_the_other(
        &mut self,
        owner: Module,
        import: &'a UseImport,
        namespace: Namespace,
    ) -> bool {
        let other = match namespace {
            Namespace::Module => Namespace::Function,
            Namespace::Function => Namespace::Module,
        };
        matches!(
            self.resolve(owner, &import.target, other),
            Binding::Item(..)
        )
    }

    fn globbed(
        &mut self,
        owner: Module,
        name: &'a str,
        namespace: Namespace,
        viewer: Option<Module>,
        declared: &BTreeMap<&'a Utf8Path, Binding<'a>>,
    ) -> BTreeMap<&'a Utf8Path, Binding<'a>> {
        let mut files = BTreeMap::new();
        let Some(scope) = self.index.scope(owner) else {
            return files;
        };
        let target_viewer = viewer.and_then(|viewer| self.index.common_ancestor(viewer, owner));
        for (file, imports) in &scope.globs {
            if declared.contains_key(file.as_path()) {
                continue;
            }
            for import in imports {
                if !self.is_importable(import, owner, viewer) {
                    continue;
                }
                let target = self.resolve(owner, &import.target, Namespace::Module);
                let Binding::Item(Item::Module(target), _) = target else {
                    continue;
                };
                let binding = self
                    .lookup(target, name, namespace, target_viewer)
                    .at_most(Confidence::Medium);
                let provided = files.entry(file.as_path()).or_insert(Binding::Unbound);
                *provided = provided.or_conflict(binding);
            }
        }
        files
    }

    fn is_importable(&self, import: &UseImport, owner: Module, viewer: Option<Module>) -> bool {
        self.index.is_visible(&import.visibility, owner, viewer)
            && (import.visibility != Visibility::Private || viewer == Some(owner))
    }
}
