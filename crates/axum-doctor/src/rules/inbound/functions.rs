use std::collections::{BTreeMap, BTreeSet};
use std::iter::successors;
use std::ops::Range;

use proc_macro2::{LineColumn, Span};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, Expr, ImplItem, Item, ItemFn, Path, Signature, TraitItem, Type};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{ProjectSnapshot, SourceFile, SourceTarget, UseImport};
use crate::route_index::{
    candidate_paths, rooted_segments, rooted_target, Caller, FunctionSymbolIndex,
    FunctionSymbolKey, ABSOLUTE,
};
use crate::source_index::{function_start, imports_of};

use super::exports::{module_imports, qualified, Exports};
use super::known_calls::segments;
use super::production_code::visit_production_code;

pub(super) struct Function<'p> {
    pub(super) file: &'p SourceFile,
    pub(super) module: Vec<String>,
    pub(super) owner: Option<String>,
    pub(super) is_trait_default: bool,
    pub(super) exported: bool,
    is_route_handler: bool,
    pub(super) signature: &'p Signature,
    pub(super) block: &'p Block,
    pub(super) range: Range<LineColumn>,
    imports: Vec<LocalImport>,
    nested: BTreeMap<String, usize>,
    enclosing: Option<usize>,
}

impl<'p> Function<'p> {
    pub(super) fn site(&self) -> (&'p camino::Utf8Path, LineColumn) {
        (&self.file.path, self.block.brace_token.span.open().start())
    }

    fn position(&self) -> Caller<'_> {
        Caller {
            target: &self.file.target,
            module: &self.module,
        }
    }
}

struct LocalImport {
    block: Range<LineColumn>,
    import: UseImport,
}

pub(super) enum CallTarget {
    Local(usize),
    Ambiguous,
    Unindexed,
}

impl CallTarget {
    pub(super) fn local(self) -> Option<usize> {
        match self {
            Self::Local(id) => Some(id),
            Self::Ambiguous | Self::Unindexed => None,
        }
    }
}

struct TypeAlias<'p> {
    target: &'p SourceTarget,
    module: Vec<String>,
    path: Vec<String>,
}

pub(in crate::rules) struct FunctionIndex<'p> {
    pub(super) functions: Vec<Function<'p>>,
    symbols: FunctionSymbolIndex,
    free: BTreeMap<FunctionSymbolKey, usize>,
    methods: BTreeMap<(&'p SourceTarget, String, String), Vec<usize>>,
    receivers: BTreeMap<String, Vec<usize>>,
    type_aliases: BTreeMap<(&'p SourceTarget, Vec<String>), Vec<TypeAlias<'p>>>,
    constants: BTreeMap<&'p str, BTreeMap<String, Vec<&'p Expr>>>,
}

impl<'p> FunctionIndex<'p> {
    pub(in crate::rules) fn new(project: &'p ProjectSnapshot) -> Self {
        let mut index = Self {
            functions: Vec::new(),
            symbols: FunctionSymbolIndex::new(&project.source_index, &project.workspace, &[]),
            free: BTreeMap::new(),
            methods: BTreeMap::new(),
            receivers: BTreeMap::new(),
            type_aliases: BTreeMap::new(),
            constants: BTreeMap::new(),
        };
        let mut libraries = BTreeMap::<_, Vec<_>>::new();
        for file in project.source_index.production_files() {
            if matches!(file.target, SourceTarget::Library { .. }) {
                libraries.entry(&file.target).or_default().push(file);
            }
        }
        let exports = libraries
            .into_iter()
            .map(|(target, files)| (target, Exports::library(&files)))
            .collect::<BTreeMap<_, _>>();
        for file in project.source_index.production_files() {
            if let Some(syntax) = file.parsed() {
                index.add_items(&exports, file, &syntax.items, &mut file.module_path.clone());
            }
            for function in file.production_functions().filter(|info| info.is_handler) {
                let key = FunctionSymbolKey::new(file, function.range.start);
                if let Some(id) = index.free.get(&key) {
                    index.functions[*id].is_route_handler = true;
                }
            }
        }
        index
    }

    pub(super) fn route_handlers(&self) -> impl Iterator<Item = usize> + '_ {
        let functions = self.functions.iter().enumerate();
        functions
            .filter(|(_, function)| function.is_route_handler)
            .map(|(id, _)| id)
    }

    fn add_items(
        &mut self,
        exports: &BTreeMap<&SourceTarget, Exports>,
        file: &'p SourceFile,
        items: &'p [Item],
        module: &mut Vec<String>,
    ) {
        let private = Exports::default();
        let public = exports.get(&file.target).unwrap_or(&private);
        for item in items {
            match item {
                Item::Fn(function) if !is_test_only(&function.attrs) => {
                    let key = FunctionSymbolKey::new(file, function_start(function).start());
                    let id = self.push(
                        file,
                        module,
                        None,
                        &function.sig,
                        &function.block,
                        function.span(),
                    );
                    self.functions[id].exported = public.function(module, function);
                    self.free.insert(key, id);
                }
                Item::Impl(item) if !is_test_only(&item.attrs) => {
                    let Type::Path(owner) = item.self_ty.as_ref() else {
                        continue;
                    };
                    let reachable = public.owner(file, module, &owner.path);
                    let public_trait = item.trait_.as_ref().map(|(_, path, _)| {
                        if public.owner(file, module, path) {
                            return true;
                        }
                        let name = qualified(file, module, path);
                        let Some((root, path)) = name.split_first() else {
                            return false;
                        };
                        self.symbols
                            .library(&file.target, root)
                            .and_then(|target| exports.get(target))
                            .is_some_and(|library| library.contains(path))
                    });
                    let Some(owner) = owner.path.segments.last() else {
                        continue;
                    };
                    for item in &item.items {
                        let ImplItem::Fn(method) = item else {
                            continue;
                        };
                        if is_test_only(&method.attrs) {
                            continue;
                        }
                        let owner = owner.ident.to_string();
                        let key = (&file.target, owner.clone(), method.sig.ident.to_string());
                        let id = self.push(
                            file,
                            module,
                            Some(owner),
                            &method.sig,
                            &method.block,
                            method.span(),
                        );
                        self.functions[id].exported = reachable
                            && public_trait
                                .unwrap_or(matches!(method.vis, syn::Visibility::Public(_)));
                        self.methods.entry(key).or_default().push(id);
                    }
                }
                Item::Trait(item) if !is_test_only(&item.attrs) => {
                    for method in &item.items {
                        let TraitItem::Fn(method) = method else {
                            continue;
                        };
                        let Some(block) = &method.default else {
                            continue;
                        };
                        if !is_test_only(&method.attrs) {
                            let owner = item.ident.to_string();
                            let id = self.push(
                                file,
                                module,
                                Some(owner),
                                &method.sig,
                                block,
                                method.span(),
                            );
                            self.functions[id].is_trait_default = true;
                            self.functions[id].exported =
                                public.owner(file, module, &Path::from(item.ident.clone()));
                        }
                    }
                }
                Item::Type(item) if !is_test_only(&item.attrs) => {
                    if let Type::Path(target) = item.ty.as_ref() {
                        let mut alias = module.clone();
                        alias.push(item.ident.to_string());
                        let target = module_path(file, module, &target.path);
                        self.type_aliases
                            .entry((&file.target, alias))
                            .or_default()
                            .push(TypeAlias {
                                target: &file.target,
                                module: module.clone(),
                                path: target,
                            });
                    }
                }
                Item::Const(item) if !is_test_only(&item.attrs) => {
                    self.constants
                        .entry(&file.package)
                        .or_default()
                        .entry(item.ident.to_string())
                        .or_default()
                        .push(&item.expr);
                }
                Item::Mod(item) if !is_test_only(&item.attrs) => {
                    let Some((_, items)) = &item.content else {
                        continue;
                    };
                    module.push(item.ident.to_string());
                    self.add_items(exports, file, items, module);
                    module.pop();
                }
                _ => {}
            }
        }
    }

    fn push(
        &mut self,
        file: &'p SourceFile,
        module: &[String],
        owner: Option<String>,
        signature: &'p Signature,
        block: &'p Block,
        span: Span,
    ) -> usize {
        let id = self.functions.len();
        if signature.receiver().is_some() {
            self.receivers
                .entry(signature.ident.to_string())
                .or_default()
                .push(id);
        }
        let mut local = LocalItems {
            file,
            block: block_range(block),
            imports: Vec::new(),
            functions: Vec::new(),
        };
        syn::visit::visit_block(&mut local, block);
        self.functions.push(Function {
            file,
            module: module.to_vec(),
            owner,
            is_trait_default: false,
            exported: false,
            is_route_handler: false,
            signature,
            block,
            range: span.start()..span.end(),
            imports: local.imports,
            nested: BTreeMap::new(),
            enclosing: None,
        });
        for function in local.functions {
            let nested = self.push(
                file,
                module,
                None,
                &function.sig,
                &function.block,
                function.span(),
            );
            self.functions[nested].enclosing = Some(id);
            self.functions[id]
                .nested
                .insert(function.sig.ident.to_string(), nested);
        }
        id
    }

    fn only_method(&self, name: &str) -> Option<usize> {
        let (first, others) = self.receivers.get(name)?.split_first()?;
        let site = self.functions[*first].site();
        others
            .iter()
            .all(|id| self.functions[*id].site() == site)
            .then_some(*first)
    }

    pub(super) fn methods_named(&self, name: &str, package: &str) -> Vec<usize> {
        if let Some(id) = self.only_method(name) {
            return vec![id];
        }
        let methods = self.receivers.get(name).into_iter().flatten().copied();
        methods
            .filter(|id| self.functions[*id].file.package == package)
            .collect()
    }

    pub(super) fn nested(&self, caller: &Function<'p>, path: &Path) -> Option<usize> {
        if path.leading_colon.is_some() || path.segments.len() != 1 {
            return None;
        }
        let name = path.segments.first()?.ident.to_string();
        self.enclosing_scopes(caller)
            .find_map(|scope| scope.nested.get(&name).copied())
    }

    pub(super) fn constants(&self, package: &str, name: &str) -> &[&'p Expr] {
        self.constants
            .get(package)
            .and_then(|constants| constants.get(name))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn resolve(&self, caller: &Function<'p>, path: &Path) -> Option<usize> {
        self.target(caller, path).local()
    }

    pub(super) fn target(&self, caller: &Function<'p>, path: &Path) -> CallTarget {
        if self.nested(caller, path).is_some() {
            return CallTarget::Ambiguous;
        }
        self.module_target(caller, path)
    }

    fn module_target(&self, caller: &Function<'p>, path: &Path) -> CallTarget {
        if self.imports_conflicting_modules(caller, &rooted_segments(path)) {
            return CallTarget::Ambiguous;
        }
        match self.candidates(caller, path).as_slice() {
            [] => CallTarget::Unindexed,
            [id] => CallTarget::Local(*id),
            _ => CallTarget::Ambiguous,
        }
    }

    pub(super) fn candidates(&self, caller: &Function<'p>, path: &Path) -> Vec<usize> {
        let (position, canonical) = self.rooted_path(caller, path);
        let keys = self.symbols.function_candidates(position, &canonical);
        if !keys.is_empty() {
            return keys
                .into_iter()
                .filter_map(|key| self.free.get(&key).copied())
                .collect();
        }
        let [prefix @ .., owner, name] = canonical.as_slice() else {
            return Vec::new();
        };
        let Some(target) = self.symbols.module_target(position, prefix) else {
            return Vec::new();
        };
        let owner = if owner == "Self" {
            let Some(owner) = caller.owner.as_ref() else {
                return Vec::new();
            };
            owner
        } else {
            owner
        };
        self.methods
            .get(&(target, owner.clone(), name.clone()))
            .cloned()
            .unwrap_or_default()
    }

    fn imports_conflicting_modules(&self, caller: &Function<'p>, path: &[String]) -> bool {
        if path.len() < 2 {
            return false;
        }
        let rest = &path[1..];
        let targets = module_imports(caller.file, &caller.module, path)
            .map(rooted_target)
            .collect::<BTreeSet<_>>();
        if targets.len() < 2 {
            return false;
        }
        let is_function = |path: &[String]| {
            self.symbols
                .resolve_function(caller.position(), path)
                .is_some()
        };
        targets
            .into_iter()
            .filter(|target| {
                is_function(&[target.as_slice(), rest].concat()) || !is_function(target)
            })
            .count()
            > 1
    }

    fn enclosing_scopes<'a>(
        &'a self,
        function: &'a Function<'p>,
    ) -> impl Iterator<Item = &'a Function<'p>> {
        successors(Some(function), |function| {
            function.enclosing.map(|id| &self.functions[id])
        })
    }

    pub(super) fn canonical_path(&self, caller: &Function<'p>, path: &Path) -> Vec<String> {
        let (_, mut path) = self.rooted_path(caller, path);
        if path.first().is_some_and(|name| name == ABSOLUTE) {
            path.remove(0);
        }
        path
    }

    fn imports_at<'a>(
        &'a self,
        caller: &'a Function<'p>,
        position: LineColumn,
    ) -> impl Iterator<Item = &'a UseImport> {
        self.enclosing_scopes(caller)
            .flat_map(|scope| &scope.imports)
            .filter(move |local| local.block.contains(&position))
            .map(|local| &local.import)
    }

    fn rooted_path<'a>(
        &'a self,
        caller: &'a Function<'p>,
        path: &Path,
    ) -> (Caller<'a>, Vec<String>) {
        let names = rooted_segments(path);
        let mut binding: Option<&UseImport> = None;
        for import in self
            .imports_at(caller, path_start(path))
            .filter(|import| import.binds(&names))
            .chain(module_imports(caller.file, &caller.module, &names).take(1))
        {
            if binding.is_some_and(|other| other.target != import.target) {
                return (caller.position(), Vec::new());
            }
            binding.get_or_insert(import);
        }
        let path = match binding {
            Some(import) => imported_path(import, &names),
            None => names,
        };
        let Some((name, owner)) = path.split_last() else {
            return (caller.position(), path);
        };
        if owner.is_empty() || self.type_aliases.is_empty() {
            return (caller.position(), path);
        }
        let target = &caller.file.target;
        let alias = candidate_paths(&caller.module, owner)
            .into_iter()
            .find_map(|owner| self.type_aliases.get(&(target, owner)))
            .or_else(|| {
                let is_absolute = owner.first().is_some_and(|name| name == ABSOLUTE);
                let (root, owner) = owner.split_at_checked(1 + usize::from(is_absolute))?;
                let target = self.symbols.library(target, root.last()?)?;
                if self.symbols.module_target(caller.position(), root)? != target {
                    return None;
                }
                self.type_aliases.get(&(target, owner.to_vec()))
            });
        match alias.map(Vec::as_slice) {
            Some([alias]) => (
                Caller {
                    target: alias.target,
                    module: &alias.module,
                },
                alias.path.iter().chain([name]).cloned().collect(),
            ),
            _ => (caller.position(), path),
        }
    }

    pub(super) fn method(&self, caller: &Function<'p>, owner: &str, name: &str) -> Option<usize> {
        let key = (&caller.file.target, owner.to_owned(), name.to_owned());
        match self.methods.get(&key)?.as_slice() {
            [id] => Some(*id),
            _ => None,
        }
    }
}

fn module_path(file: &SourceFile, module: &[String], path: &Path) -> Vec<String> {
    let path = segments(path);
    let import = module_imports(file, module, &path).next();
    match import {
        Some(import) => imported_path(import, &path),
        None => path,
    }
}

fn imported_path(import: &UseImport, path: &[String]) -> Vec<String> {
    let mut target = rooted_target(import);
    target.extend(path.iter().skip(1).cloned());
    target
}

fn path_start(path: &Path) -> LineColumn {
    if let Some(colon) = path.leading_colon {
        return colon.spans[0].start();
    }
    path.segments
        .first()
        .map_or_else(|| path.span(), |segment| segment.ident.span())
        .start()
}

fn block_range(block: &Block) -> Range<LineColumn> {
    let span = block.brace_token.span.join();
    span.start()..span.end()
}

struct LocalItems<'p> {
    file: &'p SourceFile,
    block: Range<LineColumn>,
    imports: Vec<LocalImport>,
    functions: Vec<&'p ItemFn>,
}

impl<'p> Visit<'p> for LocalItems<'p> {
    visit_production_code!('p);

    fn visit_block(&mut self, block: &'p Block) {
        let outer = std::mem::replace(&mut self.block, block_range(block));
        syn::visit::visit_block(self, block);
        self.block = outer;
    }

    fn visit_item(&mut self, item: &'p Item) {
        match item {
            Item::Fn(function) => self.functions.push(function),
            Item::Use(item) => {
                let imports = imports_of(item, &[], false, self.file.span_at(1, 1));
                let block = &self.block;
                self.imports
                    .extend(imports.into_iter().map(|import| LocalImport {
                        block: block.clone(),
                        import,
                    }));
            }
            _ => {}
        }
    }
}
