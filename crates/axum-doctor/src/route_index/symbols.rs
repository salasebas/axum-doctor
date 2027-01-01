use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;

use crate::model::{
    Confidence, ItemDeclaration, ModuleDeclaration, SourceFile, SourceIndex, SourceTarget,
    UseImport, Visibility, WorkspaceInfo,
};

use super::model::{FunctionSymbolKey, HandlerReference, Scope};
use super::names::{Binding, Item, NameResolver};
use super::paths::{candidate_paths, rooted_target, ABSOLUTE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HandlerResolution {
    pub(super) key: Option<FunctionSymbolKey>,
    pub(super) name: Option<String>,
    pub(super) qualified_path: Option<String>,
    pub(super) confidence: Confidence,
    pub(super) auth_markers: Vec<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct Caller<'a> {
    pub(crate) target: &'a SourceTarget,
    pub(crate) module: &'a [String],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Module(usize);

#[derive(Debug)]
struct ModuleNode {
    target: SourceTarget,
    path: Vec<String>,
    parent: Option<Module>,
    children: BTreeMap<String, Module>,
    scope: Option<ModuleScope>,
}

#[derive(Debug, Default)]
pub(super) struct ModuleScope {
    pub(super) type_names: BTreeMap<String, Vec<(Utf8PathBuf, ItemDeclaration)>>,
    pub(super) macro_rules: BTreeSet<String>,
    pub(super) constants: BTreeMap<String, Vec<(Utf8PathBuf, ItemDeclaration)>>,
    pub(super) imports: BTreeMap<String, Vec<(Utf8PathBuf, UseImport)>>,
    pub(super) globs: Vec<(Utf8PathBuf, Vec<UseImport>)>,
    pub(super) modules: BTreeMap<String, Vec<(Utf8PathBuf, ModuleDeclaration)>>,
}

#[derive(Debug, Default)]
pub(crate) struct FunctionSymbolIndex {
    modules: Vec<ModuleNode>,
    target_roots: BTreeMap<SourceTarget, Module>,
    crate_roots: BTreeMap<SourceTarget, BTreeMap<String, Option<Module>>>,
    functions: BTreeMap<SourceTarget, BTreeMap<String, Vec<FunctionSymbol>>>,
}

impl FunctionSymbolIndex {
    pub(crate) fn new(
        source_index: &SourceIndex,
        workspace: &WorkspaceInfo,
        auth_extractors: &[String],
    ) -> Self {
        let mut index = Self::default();
        for file in source_index.production_files() {
            let target = &file.target;
            index.declare(target, &file.module_path);
            for item in file.type_names.iter().filter(|item| !item.test_only) {
                let module = index.declare(target, &item.module_path);
                module
                    .type_names
                    .entry(item.name.clone())
                    .or_default()
                    .push((file.scanned_path.clone(), item.clone()));
            }
            for (path, name) in &file.macro_rules {
                index.declare(target, path).macro_rules.insert(name.clone());
            }
            for function in file.production_functions() {
                let mut qualified_path = function.module_path.clone();
                qualified_path.push(function.name.clone());
                index.declare(target, &function.module_path);
                let functions = index.functions.entry(target.clone()).or_default();
                functions
                    .entry(function.name.clone())
                    .or_default()
                    .push(FunctionSymbol {
                        key: FunctionSymbolKey::new(file, function.range.start),
                        auth_markers: auth_extractors
                            .iter()
                            .filter(|marker| function.identifiers.contains(*marker))
                            .cloned()
                            .collect(),
                        qualified_path,
                        visibility: function.visibility.clone(),
                    });
            }
            for constant in file.constants.iter().filter(|constant| !constant.test_only) {
                let module = index.declare(target, &constant.module_path);
                let constants = module.constants.entry(constant.name.clone()).or_default();
                constants.push((file.scanned_path.clone(), constant.clone()));
            }
            for import in file.uses.iter().filter(|import| !import.test_only) {
                let module = index.declare(target, &import.module_path);
                let import = UseImport {
                    target: rooted_target(import),
                    ..import.clone()
                };
                let path = file.scanned_path.clone();
                if import.is_glob {
                    match module.globs.last_mut() {
                        Some((last, imports)) if *last == path => imports.push(import),
                        _ => module.globs.push((path, vec![import])),
                    }
                } else {
                    let imports = module.imports.entry(import.alias.clone()).or_default();
                    imports.push((path, import));
                }
            }
            for declaration in &file.modules {
                let path = &declaration.module_path;
                index.declare(target, path);
                let module = index.declare(target, &path[..path.len().saturating_sub(1)]);
                let modules = module.modules.entry(declaration.name.clone()).or_default();
                modules.push((file.scanned_path.clone(), declaration.clone()));
            }
        }
        for functions in index.functions.values_mut().flat_map(BTreeMap::values_mut) {
            functions.sort_by(|left, right| left.module_path().cmp(right.module_path()));
        }
        index.link_libraries(source_index, workspace);
        index
    }

    fn link_libraries(&mut self, sources: &SourceIndex, workspace: &WorkspaceInfo) {
        let libraries = self
            .target_roots
            .iter()
            .filter_map(|(target, root)| {
                let SourceTarget::Library { package, name } = target else {
                    return None;
                };
                Some((package.as_str(), (name, *root)))
            })
            .collect::<BTreeMap<_, _>>();
        let owners = sources
            .production_files()
            .map(|file| (&file.target, file.package.as_str()))
            .collect::<BTreeMap<_, _>>();
        let packages = workspace
            .selected()
            .map(|package| (package.name.as_str(), package))
            .collect::<BTreeMap<_, _>>();
        for (target, owner) in owners {
            let mut roots = BTreeMap::new();
            for dependency in &packages[owner].direct_dependencies {
                if let Some(&(name, root)) = libraries.get(dependency.as_str()) {
                    let entry = roots.entry(name.clone()).or_insert(Some(root));
                    if *entry != Some(root) {
                        *entry = None;
                    }
                }
            }
            if let Some(&(name, root)) = libraries.get(owner) {
                roots.insert(name.clone(), Some(root));
            }
            self.crate_roots.insert(target.clone(), roots);
        }
    }

    fn target_root(&mut self, target: &SourceTarget) -> Module {
        if let Some(root) = self.target_roots.get(target) {
            return *root;
        }
        let root = self.push_node(target, Vec::new(), None);
        self.target_roots.insert(target.clone(), root);
        root
    }

    fn push_node(
        &mut self,
        target: &SourceTarget,
        path: Vec<String>,
        parent: Option<Module>,
    ) -> Module {
        self.modules.push(ModuleNode {
            target: target.clone(),
            path,
            parent,
            children: BTreeMap::new(),
            scope: parent.is_none().then(ModuleScope::default),
        });
        Module(self.modules.len() - 1)
    }

    fn declare(&mut self, target: &SourceTarget, path: &[String]) -> &mut ModuleScope {
        let mut module = self.target_root(target);
        for (depth, name) in path.iter().enumerate() {
            module = match self.modules[module.0].children.get(name) {
                Some(child) => *child,
                None => {
                    let child = self.push_node(target, path[..=depth].to_vec(), Some(module));
                    let children = &mut self.modules[module.0].children;
                    children.insert(name.clone(), child);
                    child
                }
            };
        }
        self.modules[module.0].scope.get_or_insert_default()
    }

    fn find(&self, target: &SourceTarget, path: &[String]) -> Option<Module> {
        let root = *self.target_roots.get(target)?;
        path.iter().try_fold(root, |module, name| {
            self.modules[module.0].children.get(name).copied()
        })
    }

    pub(super) fn scope(&self, module: Module) -> Option<&ModuleScope> {
        self.modules[module.0].scope.as_ref()
    }

    pub(super) fn import_target(
        &self,
        file: &SourceFile,
        module_path: &[String],
        name: &str,
    ) -> Option<&[String]> {
        let module = self.find(&file.target, module_path)?;
        self.scope(module)?
            .imports
            .get(name)?
            .iter()
            .find(|(path, _)| *path == file.scanned_path)
            .map(|(_, import)| import.target.as_slice())
    }

    pub(super) fn child(&self, parent: Module, name: &str) -> Option<Module> {
        let child = *self.modules[parent.0].children.get(name)?;
        self.scope(child).map(|_| child)
    }

    pub(super) fn parent(&self, module: Module) -> Option<Module> {
        self.modules[module.0].parent
    }

    pub(super) fn root(&self, module: Module) -> Module {
        self.parent(module)
            .map_or(module, |parent| self.root(parent))
    }

    pub(super) fn common_ancestor(&self, left: Module, right: Module) -> Option<Module> {
        let depth = |module: Module| self.modules[module.0].path.len();
        match depth(left).cmp(&depth(right)) {
            _ if left == right => Some(left),
            Ordering::Less => self.common_ancestor(left, self.parent(right)?),
            Ordering::Equal => self.common_ancestor(self.parent(left)?, self.parent(right)?),
            Ordering::Greater => self.common_ancestor(self.parent(left)?, right),
        }
    }

    pub(super) fn is_visible(
        &self,
        visibility: &Visibility,
        owner: Module,
        viewer: Option<Module>,
    ) -> bool {
        *visibility == Visibility::Public
            || viewer.is_some_and(|viewer| {
                let (viewer, owner) = (&self.modules[viewer.0], &self.modules[owner.0]);
                viewer.target == owner.target && visibility.reaches(&viewer.path, &owner.path)
            })
    }

    fn functions_named(&self, target: &SourceTarget, name: &str) -> &[FunctionSymbol] {
        self.functions
            .get(target)
            .and_then(|functions| functions.get(name))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn functions(&self, module: Module, name: &str) -> &[FunctionSymbol] {
        let ModuleNode { target, path, .. } = &self.modules[module.0];
        let functions = self.functions_named(target, name);
        let start = functions.partition_point(|function| function.module_path() < path);
        let end = functions.partition_point(|function| function.module_path() <= path);
        &functions[start..end]
    }

    pub(super) fn crate_root(&self, from: Module, name: &str) -> Option<Module> {
        self.crate_roots
            .get(&self.modules[from.0].target)?
            .get(name)
            .copied()
            .flatten()
    }

    pub(crate) fn library(&self, target: &SourceTarget, name: &str) -> Option<&SourceTarget> {
        self.crate_root(*self.target_roots.get(target)?, name)
            .map(|root| &self.modules[root.0].target)
    }

    pub(crate) fn module_target(
        &self,
        caller: Caller<'_>,
        path: &[String],
    ) -> Option<&SourceTarget> {
        let from = self.find(caller.target, caller.module)?;
        NameResolver::new(self)
            .module(from, path)
            .map(|module| &self.modules[module.0].target)
    }

    fn scoped_matches<'a>(
        &'a self,
        scope: &'a Scope,
        segments: &'a [String],
    ) -> Option<Vec<ResolvedFunctionSymbol<'a>>> {
        let caller = scope.caller();
        let module = self.find(caller.target, caller.module)?;
        match NameResolver::new(self).local_function(module, segments, &scope.blocks) {
            Binding::Item(Item::Function(symbol), confidence) => {
                Some(vec![ResolvedFunctionSymbol { symbol, confidence }])
            }
            Binding::Unbound => Some(self.resolve_segments(caller, segments)),
            Binding::Unresolved | Binding::Item(_, _) => None,
        }
    }

    fn handler_matches<'a>(
        &'a self,
        handler: &'a HandlerReference,
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let Some(mut matches) = self.scoped_matches(&handler.scope, &handler.segments) else {
            return Vec::new();
        };
        let caller = handler.scope.caller();
        if matches.is_empty() && handler.is_bare() {
            if let [symbol] = self.functions_named(caller.target, &handler.display_name) {
                matches.push(ResolvedFunctionSymbol {
                    symbol,
                    confidence: Confidence::Medium,
                });
            }
        }
        matches
    }

    pub(super) fn resolve(&self, handler: Option<&HandlerReference>) -> HandlerResolution {
        let matches = handler
            .map(|handler| self.handler_matches(handler))
            .unwrap_or_default();
        let name = handler.map(|handler| handler.display_name.clone());
        match matches.as_slice() {
            [resolved] => HandlerResolution {
                name,
                key: Some(resolved.symbol.key.clone()),
                qualified_path: Some(resolved.symbol.qualified_name()),
                confidence: resolved.confidence,
                auth_markers: resolved.symbol.auth_markers.clone(),
            },
            _ => HandlerResolution {
                name,
                key: None,
                qualified_path: handler.map(|handler| handler.source_path.clone()),
                confidence: Confidence::Low,
                auth_markers: if matches
                    .iter()
                    .all(|candidate| !candidate.symbol.auth_markers.is_empty())
                {
                    matches
                        .iter()
                        .flat_map(|candidate| candidate.symbol.auth_markers.iter().cloned())
                        .collect()
                } else {
                    Vec::new()
                },
            },
        }
    }

    pub(super) fn local_function_path(
        &self,
        file: &SourceFile,
        scope: &Scope,
        segments: &[String],
    ) -> Option<String> {
        match self.scoped_matches(scope, segments)?.as_slice() {
            [resolved] if resolved.symbol.key.in_file(file) => {
                Some(resolved.symbol.qualified_name())
            }
            _ => None,
        }
    }

    pub(crate) fn function_candidates(
        &self,
        caller: Caller<'_>,
        segments: &[String],
    ) -> Vec<FunctionSymbolKey> {
        self.resolve_segments(caller, segments)
            .iter()
            .map(|resolved| resolved.symbol.key.clone())
            .collect()
    }

    pub(crate) fn resolve_function(
        &self,
        caller: Caller<'_>,
        segments: &[String],
    ) -> Option<FunctionSymbolKey> {
        match self.resolve_segments(caller, segments).as_slice() {
            [resolved] => Some(resolved.symbol.key.clone()),
            _ => None,
        }
    }

    fn resolve_segments<'a>(
        &'a self,
        caller: Caller<'a>,
        segments: &'a [String],
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let Some(module) = self.find(caller.target, caller.module) else {
            return Vec::new();
        };
        let mut names = NameResolver::new(self);
        let mut matches = self.search_segments(module, segments);
        if matches.is_empty() {
            let function = names.function(module, segments);
            return function
                .map(|(symbol, confidence)| ResolvedFunctionSymbol { symbol, confidence })
                .into_iter()
                .collect();
        }
        if let [name] = segments {
            for (symbol, confidence) in names.functions_from_globs(module, name) {
                push_resolved_symbol(&mut matches, symbol, confidence);
            }
        }
        matches
    }

    fn search_segments<'a>(
        &'a self,
        module: Module,
        segments: &[String],
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let mut matches = Vec::new();
        self.push_resolved_path(module, segments, 0, &mut matches);
        for (_, import) in self
            .scope(module)
            .into_iter()
            .filter_map(|scope| scope.imports.get(segments.first()?))
            .flatten()
        {
            if import.binds(segments) {
                let target = [import.target.as_slice(), &segments[1..]].concat();
                self.push_resolved_path(module, &target, 0, &mut matches);
            }
        }
        matches
    }

    fn push_resolved_path<'a>(
        &'a self,
        module: Module,
        segments: &[String],
        depth: usize,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        if segments.first().is_some_and(|name| name == ABSOLUTE) {
            return;
        }
        let ModuleNode { target, path, .. } = &self.modules[module.0];
        for candidate in candidate_paths(path, segments) {
            self.push_resolved_qualified_path(target, &candidate, depth, matches);
        }
    }

    fn push_resolved_qualified_path<'a>(
        &'a self,
        target: &SourceTarget,
        qualified_path: &[String],
        depth: usize,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        if depth > 8 {
            return;
        }
        let Some((name, path)) = qualified_path.split_last() else {
            return;
        };
        let Some(module) = self.find(target, path) else {
            return;
        };
        for symbol in self.functions(module, name) {
            push_resolved_symbol(matches, symbol, Confidence::High);
        }
        let targets = self
            .scope(module)
            .into_iter()
            .filter_map(|scope| scope.imports.get(name))
            .flatten()
            .filter(|(_, import)| import.is_public)
            .filter(|(_, import)| import.binds(std::slice::from_ref(name)))
            .map(|(_, import)| import.target.as_slice())
            .collect::<BTreeSet<_>>();
        for target in targets {
            self.push_resolved_path(module, target, depth + 1, matches);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolvedFunctionSymbol<'a> {
    symbol: &'a FunctionSymbol,
    confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FunctionSymbol {
    pub(super) key: FunctionSymbolKey,
    auth_markers: Vec<String>,
    qualified_path: Vec<String>,
    pub(super) visibility: Visibility,
}

impl FunctionSymbol {
    fn module_path(&self) -> &[String] {
        &self.qualified_path[..self.qualified_path.len() - 1]
    }

    fn qualified_name(&self) -> String {
        self.qualified_path.join("::")
    }
}

fn push_resolved_symbol<'a>(
    symbols: &mut Vec<ResolvedFunctionSymbol<'a>>,
    symbol: &'a FunctionSymbol,
    confidence: Confidence,
) {
    if let Some(existing) = symbols
        .iter_mut()
        .find(|existing| existing.symbol.key == symbol.key)
    {
        if confidence > existing.confidence {
            existing.confidence = confidence;
        }
    } else {
        symbols.push(ResolvedFunctionSymbol { symbol, confidence });
    }
}
