use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use camino::Utf8Path;
use web_doctor_core::Confidence;

use crate::model::{UseImport, Visibility};

use super::paths::ABSOLUTE;
use super::scope::{BlockScope, LocalType};
use super::symbols::{FunctionSymbol, FunctionSymbolIndex, Module};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Namespace {
    Macro,
    Module,
    Function,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Item<'a> {
    Macro,
    Type,
    Module(Module),
    Function(&'a FunctionSymbol),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding<'a> {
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
    local: HashMap<(usize, &'a str, Namespace), Binding<'a>>,
}

impl<'a> NameResolver<'a> {
    pub(super) fn new(index: &'a FunctionSymbolIndex) -> Self {
        Self {
            index,
            bindings: HashMap::new(),
            local: HashMap::new(),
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

    pub(super) fn local_function(
        mut self,
        from: Module,
        path: &'a [String],
        blocks: &'a [Rc<BlockScope>],
    ) -> Binding<'a> {
        if let [name] = path {
            for (depth, block) in blocks.iter().enumerate().rev() {
                if block.variables.contains_key(name) {
                    return Binding::Unresolved;
                }
                let binding = self.lookup_local(from, name, Namespace::Function, &blocks[..=depth]);
                if binding != Binding::Unbound {
                    return binding;
                }
            }
            return Binding::Unbound;
        }
        match self.resolve_local(from, path, Namespace::Function, blocks) {
            None => Binding::Unbound,
            Some(Binding::Unbound) => Binding::Unresolved,
            Some(binding) => binding,
        }
    }

    fn resolve_local(
        &mut self,
        from: Module,
        path: &'a [String],
        namespace: Namespace,
        blocks: &'a [Rc<BlockScope>],
    ) -> Option<Binding<'a>> {
        let (name, rest) = path.split_first()?;
        if matches!(name.as_str(), ABSOLUTE | "crate" | "self" | "super") {
            return None;
        }
        let wanted = if rest.is_empty() {
            namespace
        } else {
            Namespace::Module
        };
        for depth in (1..=blocks.len()).rev() {
            let binding = self.lookup_local(from, name, wanted, &blocks[..depth]);
            match binding {
                Binding::Unbound => continue,
                Binding::Item(Item::Module(module), confidence) if !rest.is_empty() => {
                    return Some(
                        self.walk(from, module, rest, namespace, false)
                            .at_most(confidence),
                    );
                }
                Binding::Item(Item::Type, _) if !rest.is_empty() => {
                    return Some(Binding::Unresolved)
                }
                _ => return Some(binding),
            }
        }
        None
    }

    fn lookup_local(
        &mut self,
        from: Module,
        name: &'a str,
        namespace: Namespace,
        blocks: &'a [Rc<BlockScope>],
    ) -> Binding<'a> {
        let key = (blocks.len(), name, namespace);
        if let Some(binding) = self.local.get(&key) {
            return *binding;
        }
        let Some(block) = blocks.last() else {
            return Binding::Unbound;
        };
        match namespace {
            Namespace::Module => match block.types.get(name) {
                Some(LocalType::Module) => return Binding::Unresolved,
                Some(_) => return Binding::Item(Item::Type, Confidence::High),
                None => {}
            },
            Namespace::Function if block.values.contains(name) => return Binding::Unresolved,
            _ => {}
        }
        let imports = &block.imports;
        self.local.insert(key, Binding::Unbound);
        let mut binding = Binding::Unbound;
        for import in imports.iter().filter(|i| !i.is_glob && i.alias == name) {
            binding = binding.or_conflict(self.import_binding(from, import, namespace, blocks));
        }
        if binding == Binding::Unbound {
            for import in imports.iter().filter(|i| i.is_glob) {
                let target = self.import_target(from, import, Namespace::Module, blocks);
                let provided = match target {
                    Binding::Item(Item::Module(target), _) => self
                        .lookup(target, name, namespace, Some(from))
                        .at_most(Confidence::Medium),
                    Binding::Unresolved => Binding::Unresolved,
                    _ => continue,
                };
                binding = binding.or_conflict(provided);
            }
        }
        self.local.insert(key, binding);
        binding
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
        self.walk(from, module, names, namespace, is_bare)
    }

    fn walk(
        &mut self,
        from: Module,
        mut module: Module,
        names: &'a [String],
        namespace: Namespace,
        is_bare: bool,
    ) -> Binding<'a> {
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
                Binding::Item(Item::Type, _) if index + 1 < names.len() => {
                    return Binding::Unresolved
                }
                binding => return binding,
            }
        }
        match namespace {
            Namespace::Module => Binding::Item(Item::Module(module), confidence),
            Namespace::Function | Namespace::Macro => Binding::Unbound,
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
            Namespace::Macro => {}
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
                for (file, item) in scope.type_names.get(name).into_iter().flatten() {
                    declare(
                        file,
                        &item.visibility,
                        Binding::Item(Item::Type, Confidence::High),
                    );
                }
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
            let binding = self.import_binding(owner, import, namespace, &[]);
            if binding == Binding::Unbound {
                continue;
            }
            let declared = files.entry(file.as_path()).or_insert(Binding::Unbound);
            if index.is_visible(&import.visibility, owner, viewer) {
                *declared = declared.or_conflict(binding);
            }
        }
        files
    }

    fn import_target(
        &mut self,
        owner: Module,
        import: &'a UseImport,
        namespace: Namespace,
        blocks: &'a [Rc<BlockScope>],
    ) -> Binding<'a> {
        if let (Namespace::Macro, [name]) = (namespace, import.target.as_slice()) {
            if self
                .index
                .scope(owner)
                .is_some_and(|scope| scope.macro_rules.contains(name))
            {
                return Binding::Item(Item::Macro, Confidence::High);
            }
        }
        self.resolve_local(owner, &import.target, namespace, blocks)
            .unwrap_or_else(|| self.resolve(owner, &import.target, namespace))
    }

    fn import_binding(
        &mut self,
        owner: Module,
        import: &'a UseImport,
        namespace: Namespace,
        blocks: &'a [Rc<BlockScope>],
    ) -> Binding<'a> {
        if namespace != Namespace::Module && import.type_only {
            return Binding::Unbound;
        }
        let binding = self.import_target(owner, import, namespace, blocks);
        if binding != Binding::Unbound || namespace == Namespace::Macro {
            return binding;
        }
        if [Namespace::Module, Namespace::Function, Namespace::Macro]
            .into_iter()
            .any(|other| {
                other != namespace
                    && matches!(
                        self.import_target(owner, import, other, blocks),
                        Binding::Item(..)
                    )
            })
        {
            Binding::Unbound
        } else {
            Binding::Unresolved
        }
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
                if !self.index.is_visible(&import.visibility, owner, viewer) {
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
}
