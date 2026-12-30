use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use proc_macro2::LineColumn;

use crate::model::{
    Confidence, ConstantInfo, ModuleDeclaration, SourceFile, SourceIndex, UseImport, Visibility,
};

use super::model::{FunctionSymbolKey, HandlerReference};
use super::names::NameResolver;
use super::paths::{candidate_paths, rooted_target, ABSOLUTE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HandlerResolution {
    pub(super) key: Option<FunctionSymbolKey>,
    pub(super) qualified_path: Option<String>,
    pub(super) confidence: Confidence,
}

#[derive(Clone, Copy)]
pub(crate) struct Caller<'a> {
    pub(crate) package: &'a str,
    pub(crate) module: &'a [String],
    pub(crate) is_shadowed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Module(usize);

#[derive(Debug)]
struct ModuleNode {
    package: String,
    path: Vec<String>,
    parent: Option<Module>,
    children: BTreeMap<String, Module>,
    scope: Option<ModuleScope>,
}

#[derive(Debug, Default)]
pub(super) struct ModuleScope {
    pub(super) constants: BTreeMap<String, Vec<(Utf8PathBuf, ConstantInfo)>>,
    pub(super) imports: BTreeMap<String, Vec<(Utf8PathBuf, UseImport)>>,
    pub(super) globs: Vec<(Utf8PathBuf, Vec<UseImport>)>,
    pub(super) modules: BTreeMap<String, Vec<(Utf8PathBuf, ModuleDeclaration)>>,
}

#[derive(Debug, Default)]
pub(crate) struct FunctionSymbolIndex {
    modules: Vec<ModuleNode>,
    package_roots: BTreeMap<String, Module>,
    crate_roots: BTreeMap<String, Module>,
    functions: BTreeMap<String, BTreeMap<String, Vec<FunctionSymbol>>>,
}

impl FunctionSymbolIndex {
    pub(crate) fn new(source_index: &SourceIndex) -> Self {
        let mut index = Self::default();
        for file in source_index.production_files() {
            let package = file.package.as_str();
            index.declare(package, &file.module_path);
            for function in file.production_functions() {
                let mut qualified_path = function.module_path.clone();
                qualified_path.push(function.name.clone());
                index.declare(package, &function.module_path);
                let functions = index.functions.entry(package.to_owned()).or_default();
                functions
                    .entry(function.name.clone())
                    .or_default()
                    .push(FunctionSymbol {
                        package: package.to_owned(),
                        qualified_path,
                        file: file.scanned_path.clone(),
                        start: function.range.start,
                        visibility: function.visibility.clone(),
                    });
            }
            for constant in file.constants.iter().filter(|constant| !constant.test_only) {
                let module = index.declare(package, &constant.module_path);
                let constants = module.constants.entry(constant.name.clone()).or_default();
                constants.push((file.scanned_path.clone(), constant.clone()));
            }
            for import in file.uses.iter().filter(|import| !import.test_only) {
                let module = index.declare(package, &import.module_path);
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
                index.declare(package, path);
                let module = index.declare(package, &path[..path.len().saturating_sub(1)]);
                let modules = module.modules.entry(declaration.name.clone()).or_default();
                modules.push((file.scanned_path.clone(), declaration.clone()));
            }
        }
        for functions in index.functions.values_mut().flat_map(BTreeMap::values_mut) {
            functions.sort_by(|left, right| left.module_path().cmp(right.module_path()));
        }
        index
    }

    fn package_root(&mut self, package: &str) -> Module {
        if let Some(root) = self.package_roots.get(package) {
            return *root;
        }
        let root = self.push_node(package, Vec::new(), None);
        self.package_roots.insert(package.to_owned(), root);
        root
    }

    fn push_node(&mut self, package: &str, path: Vec<String>, parent: Option<Module>) -> Module {
        self.modules.push(ModuleNode {
            package: package.to_owned(),
            path,
            parent,
            children: BTreeMap::new(),
            scope: None,
        });
        Module(self.modules.len() - 1)
    }

    fn declare(&mut self, package: &str, path: &[String]) -> &mut ModuleScope {
        let mut module = self.package_root(package);
        for (depth, name) in path.iter().enumerate() {
            module = match self.modules[module.0].children.get(name) {
                Some(child) => *child,
                None => {
                    let child = self.push_node(package, path[..=depth].to_vec(), Some(module));
                    let children = &mut self.modules[module.0].children;
                    children.insert(name.clone(), child);
                    child
                }
            };
        }
        self.modules[module.0].scope.get_or_insert_default()
    }

    fn find(&self, package: &str, path: &[String]) -> Option<Module> {
        let root = *self.package_roots.get(package)?;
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
        let module = self.find(&file.package, module_path)?;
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
                viewer.package == owner.package && visibility.reaches(&viewer.path, &owner.path)
            })
    }

    fn functions_named(&self, package: &str, name: &str) -> &[FunctionSymbol] {
        self.functions
            .get(package)
            .and_then(|functions| functions.get(name))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn functions(&self, module: Module, name: &str) -> &[FunctionSymbol] {
        let ModuleNode { package, path, .. } = &self.modules[module.0];
        let functions = self.functions_named(package, name);
        let start = functions.partition_point(|function| function.module_path() < path);
        let end = functions.partition_point(|function| function.module_path() <= path);
        &functions[start..end]
    }

    pub(crate) fn with_crates(mut self, packages_by_crate: BTreeMap<String, String>) -> Self {
        self.crate_roots = packages_by_crate
            .into_iter()
            .map(|(name, package)| (name, self.package_root(&package)))
            .collect();
        self
    }

    pub(super) fn crate_root(&self, name: &str) -> Option<Module> {
        self.crate_roots.get(name).copied()
    }

    pub(crate) fn package_of_crate(&self, name: &str) -> Option<&str> {
        self.crate_root(name).map(|root| self.package(root))
    }

    fn package(&self, module: Module) -> &str {
        &self.modules[module.0].package
    }

    pub(crate) fn module_package<'a>(
        &'a self,
        caller: Caller<'a>,
        path: &'a [String],
    ) -> Option<&'a str> {
        let from = self.find(caller.package, caller.module)?;
        NameResolver::new(self)
            .module(from, path)
            .map(|module| self.package(module))
    }

    pub(super) fn resolve(
        &self,
        caller: Caller<'_>,
        handler: &HandlerReference,
    ) -> HandlerResolution {
        let matches = self.resolve_segments(caller, &handler.segments);

        if matches.len() == 1 {
            let resolved = &matches[0];
            return HandlerResolution {
                key: Some(resolved.symbol.key()),
                qualified_path: Some(resolved.symbol.qualified_name()),
                confidence: resolved.confidence,
            };
        }

        if matches.is_empty() && handler.is_bare() {
            let named = self.functions_named(caller.package, &handler.display_name);
            if let [symbol, rest @ ..] = named {
                if rest.iter().all(|other| same_symbol(symbol, other)) {
                    return HandlerResolution {
                        key: Some(symbol.key()),
                        qualified_path: Some(symbol.qualified_name()),
                        confidence: Confidence::Medium,
                    };
                }
            }
        }

        HandlerResolution {
            key: None,
            qualified_path: None,
            confidence: Confidence::Low,
        }
    }

    pub(super) fn resolve_function_path(
        &self,
        caller: Caller<'_>,
        segments: &[String],
    ) -> Option<(String, Confidence)> {
        let matches = self.resolve_segments(caller, segments);
        (matches.len() == 1).then(|| {
            let resolved = &matches[0];
            (resolved.symbol.qualified_name(), resolved.confidence)
        })
    }

    pub(crate) fn function_candidates(
        &self,
        caller: Caller<'_>,
        segments: &[String],
    ) -> Vec<FunctionSymbolKey> {
        self.resolve_segments(caller, segments)
            .iter()
            .map(|resolved| resolved.symbol.key())
            .collect()
    }

    pub(crate) fn resolve_function(
        &self,
        caller: Caller<'_>,
        segments: &[String],
    ) -> Option<FunctionSymbolKey> {
        match self.resolve_segments(caller, segments).as_slice() {
            [resolved] => Some(resolved.symbol.key()),
            _ => None,
        }
    }

    fn resolve_segments<'a>(
        &'a self,
        caller: Caller<'a>,
        segments: &'a [String],
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let Some(module) = self.find(caller.package, caller.module) else {
            return Vec::new();
        };
        let mut names = NameResolver::new(self);
        let mut matches = self.search_segments(module, segments);
        if matches.is_empty() && !caller.is_shadowed {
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
        if let [root, name, path @ ..] = segments {
            if root == ABSOLUTE {
                if let Some(package) = self.package_of_crate(name) {
                    self.push_resolved_qualified_path(package, path, depth, matches);
                }
                return;
            }
        }
        let ModuleNode { package, path, .. } = &self.modules[module.0];
        for candidate in candidate_paths(path, segments) {
            self.push_resolved_qualified_path(package, &candidate, depth, matches);
        }
    }

    fn push_resolved_qualified_path<'a>(
        &'a self,
        package: &str,
        qualified_path: &[String],
        depth: usize,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        if depth > 8 {
            return;
        }
        let next = depth + 1;
        if let Some((name, path)) = qualified_path.split_first() {
            if let Some(package) = self.package_of_crate(name) {
                self.push_resolved_qualified_path(package, path, next, matches);
            }
        }

        let Some((name, path)) = qualified_path.split_last() else {
            return;
        };
        let Some(module) = self.find(package, path) else {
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
            self.push_resolved_path(module, target, next, matches);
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
    package: String,
    qualified_path: Vec<String>,
    pub(super) file: Utf8PathBuf,
    start: LineColumn,
    pub(super) visibility: Visibility,
}

impl FunctionSymbol {
    fn key(&self) -> FunctionSymbolKey {
        FunctionSymbolKey {
            package: self.package.clone(),
            file: self.file.clone(),
            start: self.start,
        }
    }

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
        .find(|existing| same_symbol(existing.symbol, symbol))
    {
        if confidence > existing.confidence {
            existing.confidence = confidence;
        }
    } else {
        symbols.push(ResolvedFunctionSymbol { symbol, confidence });
    }
}

fn same_symbol(left: &FunctionSymbol, right: &FunctionSymbol) -> bool {
    left.package == right.package && left.file == right.file && left.start == right.start
}
