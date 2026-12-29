use std::collections::BTreeMap;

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
        let mut matches = Vec::new();
        for candidate_path in candidate_paths(current_module, segments) {
            self.push_resolved_qualified_path(
                package,
                &candidate_path,
                Confidence::High,
                0,
                &mut matches,
            );
        }

        let Some(first) = segments.first() else {
            return matches;
        };

        for import in self.imports.iter().filter(|import| {
            import.package == package && import.import.module_path == current_module
        }) {
            if import.import.is_glob {
                if segments.len() == 1 {
                    let mut target = import.import.target.clone();
                    target.push(first.clone());
                    self.push_import_target(package, &import.import, &target, &mut matches);
                }
                continue;
            }

            if import.import.alias == first.as_str() {
                let mut target = import.import.target.clone();
                target.extend_from_slice(&segments[1..]);
                self.push_import_target(package, &import.import, &target, &mut matches);
            }
        }

        matches
    }

    fn push_import_target<'a>(
        &'a self,
        package: &str,
        import: &UseImport,
        target: &[String],
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        let confidence = if import.is_glob {
            Confidence::Medium
        } else {
            Confidence::High
        };
        for candidate_path in candidate_paths(&import.module_path, target) {
            self.push_resolved_qualified_path(package, &candidate_path, confidence, 0, matches);
        }
    }

    fn push_resolved_qualified_path<'a>(
        &'a self,
        package: &str,
        qualified_path: &[String],
        confidence: Confidence,
        depth: usize,
        matches: &mut Vec<ResolvedFunctionSymbol<'a>>,
    ) {
        if depth > 8 {
            return;
        }

        for symbol in self
            .symbols
            .iter()
            .filter(|symbol| symbol.package == package && symbol.qualified_path == qualified_path)
        {
            push_resolved_symbol(matches, symbol, confidence);
        }

        if let Some((name, path)) = qualified_path.split_first() {
            if let Some(package) = self.packages_by_crate.get(name) {
                self.push_resolved_qualified_path(package, path, confidence, depth + 1, matches);
            }
        }

        let Some((alias, module_path)) = qualified_path.split_last() else {
            return;
        };
        for import in self.imports.iter().filter(|import| {
            import.package == package
                && import.import.is_public
                && !import.import.is_glob
                && import.import.module_path == module_path
                && import.import.alias == alias.as_str()
        }) {
            for target in candidate_paths(&import.import.module_path, &import.import.target) {
                self.push_resolved_qualified_path(package, &target, confidence, depth + 1, matches);
            }
        }
    }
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
