use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{
    Confidence, ConstantInfo, ModuleDeclaration, SourceFile, SourceIndex, UseImport, Visibility,
};

use super::model::{FunctionSymbolKey, HandlerReference};
use super::names::{Module, NameResolver};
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
    pub(crate) test_only: bool,
    pub(crate) is_shadowed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ModuleScope {
    pub(super) functions: Vec<FunctionSymbol>,
    pub(super) constants: Vec<(Utf8PathBuf, ConstantInfo)>,
    pub(super) imports: Vec<(Utf8PathBuf, UseImport)>,
    pub(super) modules: Vec<(Utf8PathBuf, ModuleDeclaration)>,
    is_test: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FunctionSymbolIndex {
    packages: BTreeMap<String, BTreeMap<Vec<String>, ModuleScope>>,
    packages_by_crate: BTreeMap<String, String>,
}

impl FunctionSymbolIndex {
    pub(crate) fn new(source_index: &SourceIndex) -> Self {
        let mut packages = BTreeMap::<_, BTreeMap<_, ModuleScope>>::new();
        for file in &source_index.files {
            let modules = packages.entry(file.package.clone()).or_default();
            modules.entry(file.module_path.clone()).or_default().is_test |= is_test_file(file);
            for function in &file.functions {
                let mut qualified_path = function.module_path.clone();
                qualified_path.push(function.name.clone());
                let symbol = FunctionSymbol {
                    package: file.package.clone(),
                    qualified_path,
                    file: file.scanned_path.clone(),
                    start_line: function.range.start.line,
                    name: function.name.clone(),
                    visibility: function.visibility.clone(),
                    test_only: function.test_only,
                };
                let module = modules.entry(function.module_path.clone()).or_default();
                module.functions.push(symbol);
            }
            for constant in &file.constants {
                let module = modules.entry(constant.module_path.clone()).or_default();
                let constant = (file.scanned_path.clone(), constant.clone());
                module.constants.push(constant);
            }
            for import in &file.uses {
                let module = modules.entry(import.module_path.clone()).or_default();
                let import = UseImport {
                    target: rooted_target(import),
                    ..import.clone()
                };
                module.imports.push((file.scanned_path.clone(), import));
            }
            for declaration in &file.modules {
                let path = &declaration.module_path;
                modules.entry(path.clone()).or_default();
                let parent = path[..path.len().saturating_sub(1)].to_vec();
                let module = modules.entry(parent).or_default();
                let declaration = (file.scanned_path.clone(), declaration.clone());
                module.modules.push(declaration);
            }
        }
        for modules in packages.values_mut() {
            let mut only_in_tests = BTreeMap::new();
            for (_, declaration) in modules.values().flat_map(|module| &module.modules) {
                *only_in_tests
                    .entry(declaration.module_path.clone())
                    .or_insert(true) &= declaration.test_only;
            }
            for (path, only_in_tests) in only_in_tests {
                modules.entry(path).or_default().is_test |= only_in_tests;
            }
        }
        Self {
            packages,
            packages_by_crate: BTreeMap::new(),
        }
    }

    pub(super) fn module(&self, module: Module<'_>) -> Option<&ModuleScope> {
        self.packages.get(module.package)?.get(module.path)
    }

    pub(super) fn child<'a>(&'a self, parent: Module<'_>, name: &str) -> Option<Module<'a>> {
        let (package, modules) = self.packages.get_key_value(parent.package)?;
        let path = [parent.path, &[name.to_owned()]].concat();
        let (path, _) = modules.get_key_value(&path)?;
        Some(Module { package, path })
    }

    fn is_test_module(&self, module: Module<'_>) -> bool {
        (0..=module.path.len()).any(|end| {
            let path = &module.path[..end];
            self.module(Module { path, ..module })
                .is_some_and(|module| module.is_test)
        })
    }

    pub(crate) fn with_crates(mut self, packages_by_crate: BTreeMap<String, String>) -> Self {
        self.packages_by_crate = packages_by_crate;
        self
    }

    pub(crate) fn package_of_crate(&self, name: &str) -> Option<&str> {
        self.packages_by_crate.get(name).map(String::as_str)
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
            let mut bare_matches = Vec::new();
            for symbol in self
                .packages
                .get(caller.package)
                .into_iter()
                .flat_map(BTreeMap::values)
                .flat_map(|module| &module.functions)
                .filter(|symbol| symbol.name == handler.display_name)
            {
                push_unique_symbol(&mut bare_matches, symbol);
            }

            if bare_matches.len() == 1 {
                let symbol = bare_matches[0];
                return HandlerResolution {
                    key: Some(symbol.key()),
                    qualified_path: Some(symbol.qualified_name()),
                    confidence: Confidence::Medium,
                };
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
        let module = Module {
            package: caller.package,
            path: caller.module,
        };
        let in_tests = caller.test_only || self.is_test_module(module);
        let mut names = NameResolver::new(self, in_tests);
        let mut matches = self.search_segments(module, segments, in_tests);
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
        module: Module<'_>,
        segments: &[String],
        in_tests: bool,
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let mut matches = Vec::new();
        let search = Search { in_tests, depth: 0 };
        self.push_resolved_path(module, segments, search, &mut matches);
        for (_, import) in self
            .module(module)
            .into_iter()
            .flat_map(|scope| &scope.imports)
        {
            if import.binds(segments) && (in_tests || !import.test_only) {
                let target = [import.target.as_slice(), &segments[1..]].concat();
                self.push_resolved_path(module, &target, search, &mut matches);
            }
        }
        matches
    }

    fn push_resolved_path<'a>(
        &'a self,
        module: Module<'_>,
        segments: &[String],
        search: Search,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        if let [root, name, path @ ..] = segments {
            if root == ABSOLUTE {
                if let Some(package) = self.package_of_crate(name) {
                    self.push_resolved_qualified_path(package, path, search, matches);
                }
                return;
            }
        }
        for candidate in candidate_paths(module.path, segments) {
            self.push_resolved_qualified_path(module.package, &candidate, search, matches);
        }
    }

    fn push_resolved_qualified_path<'a>(
        &'a self,
        package: &str,
        qualified_path: &[String],
        search: Search,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        if search.depth > 8 {
            return;
        }
        let next = Search {
            depth: search.depth + 1,
            ..search
        };
        if let Some((name, path)) = qualified_path.split_first() {
            if let Some(package) = self.packages_by_crate.get(name) {
                self.push_resolved_qualified_path(package, path, next, matches);
            }
        }

        let Some((name, path)) = qualified_path.split_last() else {
            return;
        };
        let module = Module { package, path };
        let Some(scope) = self.module(module) else {
            return;
        };
        if self.is_test_module(module) && !search.in_tests {
            return;
        }
        for symbol in &scope.functions {
            if symbol.name == *name && (search.in_tests || !symbol.test_only) {
                push_resolved_symbol(matches, symbol, Confidence::High);
            }
        }
        let targets = scope
            .imports
            .iter()
            .filter(|(_, import)| import.is_public && (search.in_tests || !import.test_only))
            .filter(|(_, import)| import.binds(std::slice::from_ref(name)))
            .map(|(_, import)| import.target.as_slice())
            .collect::<BTreeSet<_>>();
        for target in targets {
            self.push_resolved_path(module, target, next, matches);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Search {
    in_tests: bool,
    depth: usize,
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
    start_line: usize,
    pub(super) name: String,
    pub(super) visibility: Visibility,
    pub(super) test_only: bool,
}

impl FunctionSymbol {
    fn key(&self) -> FunctionSymbolKey {
        FunctionSymbolKey {
            package: self.package.clone(),
            file: self.file.clone(),
            start_line: self.start_line,
            name: self.name.clone(),
        }
    }

    fn qualified_name(&self) -> String {
        self.qualified_path.join("::")
    }
}

fn push_unique_symbol<'a>(symbols: &mut Vec<&'a FunctionSymbol>, symbol: &'a FunctionSymbol) {
    if !symbols.iter().any(|existing| same_symbol(existing, symbol)) {
        symbols.push(symbol);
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
    left.package == right.package
        && left.file == right.file
        && left.start_line == right.start_line
        && left.name == right.name
}

fn is_test_file(file: &SourceFile) -> bool {
    let syntax = file.parsed();
    !file.module_path.is_empty() && syntax.is_some_and(|syntax| is_test_only(&syntax.attrs))
}
