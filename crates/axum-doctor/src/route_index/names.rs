use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};

use crate::model::{Confidence, UseImport, Visibility};

use super::paths::ABSOLUTE;
use super::symbols::{FunctionSymbol, FunctionSymbolIndex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Module<'a> {
    pub(super) package: &'a str,
    pub(super) path: &'a [String],
}

impl<'a> Module<'a> {
    fn common_ancestor(self, other: Self) -> Option<Self> {
        let shared = self.path.iter().zip(other.path);
        let len = shared.take_while(|(left, right)| left == right).count();
        (self.package == other.package).then(|| Self {
            path: &self.path[..len],
            ..self
        })
    }

    fn sees(self, visibility: &Visibility, owner: Self) -> bool {
        self.package == owner.package && visibility.reaches(self.path, owner.path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Namespace {
    Module,
    Function,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item<'a> {
    Module(Module<'a>),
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

type Lookup<'a> = (Module<'a>, &'a str, Namespace, Option<Module<'a>>);

pub(super) struct NameResolver<'a> {
    index: &'a FunctionSymbolIndex,
    bindings: BTreeMap<Lookup<'a>, Binding<'a>>,
}

impl<'a> NameResolver<'a> {
    pub(super) fn new(index: &'a FunctionSymbolIndex) -> Self {
        Self {
            index,
            bindings: BTreeMap::new(),
        }
    }

    pub(super) fn function(
        &mut self,
        module: Module<'a>,
        path: &'a [String],
    ) -> Option<(&'a FunctionSymbol, Confidence)> {
        match self.resolve(module, path, Namespace::Function) {
            Binding::Item(Item::Function(symbol), confidence) => Some((symbol, confidence)),
            _ => None,
        }
    }

    pub(super) fn module(&mut self, from: Module<'a>, path: &'a [String]) -> Option<Module<'a>> {
        match self.resolve(from, path, Namespace::Module) {
            Binding::Item(Item::Module(module), _) => Some(module),
            _ => None,
        }
    }

    pub(super) fn functions_from_globs(
        &mut self,
        module: Module<'a>,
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

    fn resolve(
        &mut self,
        from: Module<'a>,
        path: &'a [String],
        namespace: Namespace,
    ) -> Binding<'a> {
        let mut module = from;
        let mut names = path;
        let is_absolute = path.first().is_some_and(|name| name == ABSOLUTE);
        if let ([_, name, rest @ ..], true) = (path, is_absolute) {
            let Some(package) = self.index.package_of_crate(name) else {
                return Binding::Unbound;
            };
            module = Module { package, path: &[] };
            names = rest;
        }
        while let [keyword, rest @ ..] = names {
            let depth = match keyword.as_str() {
                "crate" => 0,
                "self" => module.path.len(),
                "super" => module.path.len().saturating_sub(1),
                _ => break,
            };
            module.path = &module.path[..depth];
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
                if let Some(package) = self.index.package_of_crate(name) {
                    let root = Module { package, path: &[] };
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
        owner: Module<'a>,
        name: &'a str,
        namespace: Namespace,
        viewer: Option<Module<'a>>,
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
        owner: Module<'a>,
        name: &'a str,
        namespace: Namespace,
        viewer: Option<Module<'a>>,
    ) -> BTreeMap<&'a Utf8Path, Binding<'a>> {
        let mut files = BTreeMap::new();
        let Some(scope) = self.index.module(owner) else {
            return files;
        };
        let mut declare = |file, visibility, binding| {
            let declared = files.entry(file).or_insert(Binding::Unbound);
            if is_visible(visibility, owner, viewer) {
                *declared = declared.or_conflict(binding);
            }
        };
        match namespace {
            Namespace::Function => {
                for symbol in &scope.functions {
                    if symbol.name == name {
                        let item = Binding::Item(Item::Function(symbol), Confidence::High);
                        declare(symbol.file.as_path(), &symbol.visibility, item);
                    }
                }
                for (file, constant) in &scope.constants {
                    if constant.name == name {
                        declare(file, &constant.visibility, Binding::Unresolved);
                    }
                }
            }
            Namespace::Module => {
                if let Some(module) = self.index.child(owner, name) {
                    let item = Binding::Item(Item::Module(module), Confidence::High);
                    let mut declarations = scope
                        .modules
                        .iter()
                        .filter(|(_, module)| module.name == name)
                        .peekable();
                    if declarations.peek().is_none() {
                        declare(Utf8Path::new(""), &Visibility::Public, item);
                    }
                    for (file, module) in declarations {
                        if !module.test_only {
                            declare(file, &module.visibility, item);
                        }
                    }
                }
            }
        }

        for (file, import) in self.imports(owner) {
            let binds = !import.is_glob
                && import.alias == name
                && (namespace == Namespace::Module || !import.type_only);
            if !binds {
                continue;
            }
            let binding = match self.resolve(owner, &import.target, namespace) {
                Binding::Unbound if self.names_only_the_other(owner, import, namespace) => continue,
                Binding::Unbound => Binding::Unresolved,
                binding => binding,
            };
            let declared = files.entry(file.as_path()).or_insert(Binding::Unbound);
            if is_importable(import, owner, viewer) {
                *declared = declared.or_conflict(binding);
            }
        }
        files
    }

    fn names_only_the_other(
        &mut self,
        owner: Module<'a>,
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
        owner: Module<'a>,
        name: &'a str,
        namespace: Namespace,
        viewer: Option<Module<'a>>,
        declared: &BTreeMap<&'a Utf8Path, Binding<'a>>,
    ) -> BTreeMap<&'a Utf8Path, Binding<'a>> {
        let mut files = BTreeMap::new();
        for (file, import) in self.imports(owner) {
            let is_shadowed = declared.contains_key(file.as_path());
            if !import.is_glob || is_shadowed || !is_importable(import, owner, viewer) {
                continue;
            }
            let target = self.resolve(owner, &import.target, Namespace::Module);
            let Binding::Item(Item::Module(target), _) = target else {
                continue;
            };
            let viewer = viewer.and_then(|viewer| viewer.common_ancestor(owner));
            let binding = self
                .lookup(target, name, namespace, viewer)
                .at_most(Confidence::Medium);
            let provided = files.entry(file.as_path()).or_insert(Binding::Unbound);
            *provided = provided.or_conflict(binding);
        }
        files
    }

    fn imports(&self, owner: Module<'a>) -> &'a [(Utf8PathBuf, UseImport)] {
        self.index
            .module(owner)
            .map(|scope| scope.imports.as_slice())
            .unwrap_or_default()
    }
}

fn is_visible(visibility: &Visibility, owner: Module<'_>, viewer: Option<Module<'_>>) -> bool {
    *visibility == Visibility::Public || viewer.is_some_and(|viewer| viewer.sees(visibility, owner))
}

fn is_importable(import: &UseImport, owner: Module<'_>, viewer: Option<Module<'_>>) -> bool {
    is_visible(&import.visibility, owner, viewer)
        && (import.visibility != Visibility::Private || viewer == Some(owner))
}
