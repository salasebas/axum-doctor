use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;

use crate::model::{Confidence, SourceIndex, UseImport};

use super::model::{FunctionSymbolKey, HandlerReference};
use super::paths::candidate_paths;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HandlerResolution {
    pub(super) key: Option<FunctionSymbolKey>,
    pub(super) qualified_path: Option<String>,
    pub(super) confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FunctionSymbolIndex {
    symbols: Vec<FunctionSymbol>,
    imports: Vec<IndexedUseImport>,
    packages_by_crate: BTreeMap<String, String>,
}

impl FunctionSymbolIndex {
    pub(crate) fn new(source_index: &SourceIndex) -> Self {
        let symbols = source_index
            .files
            .iter()
            .flat_map(|file| {
                file.functions.iter().map(|function| {
                    let mut qualified_path = function.module_path.clone();
                    qualified_path.push(function.name.clone());
                    FunctionSymbol {
                        package: file.package.clone(),
                        qualified_path,
                        file: file.relative_path.clone(),
                        start_line: function.start_line,
                        name: function.name.clone(),
                    }
                })
            })
            .collect();
        let imports = source_index
            .files
            .iter()
            .flat_map(|file| {
                file.uses.iter().cloned().map(|import| IndexedUseImport {
                    package: file.package.clone(),
                    import,
                })
            })
            .collect();
        Self {
            symbols,
            imports,
            packages_by_crate: BTreeMap::new(),
        }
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
        package: &str,
        current_module: &[String],
        handler: &HandlerReference,
    ) -> HandlerResolution {
        let matches = self.resolve_segments(package, current_module, &handler.segments);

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
                .symbols
                .iter()
                .filter(|symbol| symbol.package == package && symbol.name == handler.display_name)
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
        package: &str,
        current_module: &[String],
        segments: &[String],
    ) -> Option<(String, Confidence)> {
        let matches = self.resolve_segments(package, current_module, segments);
        (matches.len() == 1).then(|| {
            let resolved = &matches[0];
            (resolved.symbol.qualified_name(), resolved.confidence)
        })
    }

    pub(crate) fn resolve_function(
        &self,
        package: &str,
        current_module: &[String],
        segments: &[String],
    ) -> Option<FunctionSymbolKey> {
        match self
            .resolve_segments(package, current_module, segments)
            .as_slice()
        {
            [resolved] => Some(resolved.symbol.key()),
            _ => None,
        }
    }

    fn resolve_segments<'a>(
        &'a self,
        package: &str,
        current_module: &[String],
        segments: &[String],
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let direct = self.search_segments(package, current_module, segments, false);
        if direct.is_empty() {
            self.search_segments(package, current_module, segments, true)
        } else {
            direct
        }
    }

    fn search_segments<'a>(
        &'a self,
        package: &str,
        current_module: &[String],
        segments: &[String],
        follows_modules: bool,
    ) -> Vec<ResolvedFunctionSymbol<'a>> {
        let mut matches = Vec::new();
        let search = Search {
            confidence: Confidence::High,
            follows_modules,
            is_root_guess: false,
            depth: 0,
        };
        self.push_resolved_path(package, current_module, segments, search, &mut matches);

        let Some(first) = segments.first() else {
            return matches;
        };

        for IndexedUseImport { import, .. } in self.imports.iter().filter(|import| {
            import.package == package && import.import.module_path == current_module
        }) {
            let (confidence, rest) = if import.is_glob && segments.len() == 1 {
                (Confidence::Medium, std::slice::from_ref(first))
            } else if import.binds(segments) {
                (Confidence::High, &segments[1..])
            } else {
                continue;
            };
            let target = [import.target.as_slice(), rest].concat();
            let search = Search {
                confidence,
                ..search
            };
            self.push_resolved_path(package, current_module, &target, search, &mut matches);
        }

        matches
    }

    fn push_resolved_path<'a>(
        &'a self,
        package: &str,
        module: &[String],
        segments: &[String],
        search: Search,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        let candidates = candidate_paths(module, segments);
        for (candidate, is_root_guess) in candidates.iter().zip([false, true]) {
            let search = Search {
                is_root_guess,
                ..search
            };
            self.push_resolved_qualified_path(package, candidate, search, matches);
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

        for symbol in self
            .symbols
            .iter()
            .filter(|symbol| symbol.package == package && symbol.qualified_path == qualified_path)
        {
            push_resolved_symbol(matches, symbol, search.confidence);
        }

        let next = Search {
            is_root_guess: false,
            depth: search.depth + 1,
            ..search
        };
        if let Some((name, path)) = qualified_path.split_first() {
            if let Some(package) = self.packages_by_crate.get(name) {
                self.push_resolved_qualified_path(package, path, next, matches);
            }
        }

        for (module, targets) in self.reexport_targets(package, qualified_path) {
            let rest = &qualified_path[module.len() + 1..];
            let follows_module =
                search.follows_modules && !search.is_root_guess && targets.len() == 1;
            if !rest.is_empty() && !follows_module {
                continue;
            }
            for target in targets {
                let path = [target, rest].concat();
                self.push_resolved_path(package, module, &path, next, matches);
            }
        }
    }

    fn reexport_targets(
        &self,
        package: &str,
        path: &[String],
    ) -> BTreeMap<&[String], BTreeSet<&[String]>> {
        let mut targets = BTreeMap::<_, BTreeSet<_>>::new();
        for IndexedUseImport { import, .. } in self
            .imports
            .iter()
            .filter(|indexed| indexed.import.is_public && indexed.package == package)
        {
            let module = import.module_path.as_slice();
            if path
                .strip_prefix(module)
                .is_some_and(|path| import.binds(path))
            {
                targets
                    .entry(module)
                    .or_default()
                    .insert(import.target.as_slice());
            }
        }
        targets
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Search {
    confidence: Confidence,
    follows_modules: bool,
    is_root_guess: bool,
    depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexedUseImport {
    package: String,
    import: UseImport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolvedFunctionSymbol<'a> {
    symbol: &'a FunctionSymbol,
    confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSymbol {
    package: String,
    qualified_path: Vec<String>,
    file: Utf8PathBuf,
    start_line: usize,
    name: String,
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
