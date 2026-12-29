use std::collections::{BTreeMap, BTreeSet};
use std::iter::successors;
use std::ops::Range;

use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, ImplItem, Item, ItemFn, Path, Signature, TraitItem, Type};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{ProjectSnapshot, SourceFile, TargetInfo, UseImport, Visibility};
use crate::route_index::{
    candidate_paths, rooted_segments, rooted_target, Caller, FunctionSymbolIndex,
    FunctionSymbolKey, ABSOLUTE,
};
use crate::rules::production::production_files;

use crate::source_index::imports_of;

use super::known_calls::segments;
use super::production_code::visit_production_code;

pub(super) struct Function<'p> {
    pub(super) file: &'p SourceFile,
    pub(super) module: Vec<String>,
    pub(super) owner: Option<String>,
    pub(super) is_trait_default: bool,
    pub(super) exported: bool,
    pub(super) signature: &'p Signature,
    pub(super) block: &'p Block,
    imports: Vec<LocalImport>,
    nested: BTreeSet<String>,
    enclosing: Option<usize>,
}

impl Function<'_> {
    fn position(&self) -> Caller<'_> {
        Caller {
            package: &self.file.package,
            module: &self.module,
            test_only: false,
            is_shadowed: false,
        }
    }
}

struct LocalImport {
    block: Range<LineColumn>,
    import: UseImport,
}

pub(super) struct FunctionIndex<'p> {
    pub(super) functions: Vec<Function<'p>>,
    symbols: FunctionSymbolIndex,
    free: BTreeMap<FunctionSymbolKey, usize>,
    methods: BTreeMap<(&'p str, String, String), Vec<usize>>,
    type_aliases: BTreeMap<(&'p str, Vec<String>), Vec<Vec<String>>>,
    names: BTreeSet<String>,
}

impl<'p> FunctionIndex<'p> {
    pub(super) fn new(project: &'p ProjectSnapshot) -> Self {
        let libraries = project
            .workspace
            .selected()
            .flat_map(|package| {
                package
                    .targets
                    .iter()
                    .filter(|target| target.kind.iter().any(|kind| kind.contains("lib")))
                    .map(|target| (package.name.as_str(), target))
            })
            .collect::<BTreeMap<_, _>>();
        let crates = libraries
            .iter()
            .map(|(package, target)| (target.name.replace('-', "_"), (*package).to_owned()))
            .collect();
        let mut index = Self {
            functions: Vec::new(),
            symbols: FunctionSymbolIndex::new(&project.source_index).with_crates(crates),
            free: BTreeMap::new(),
            methods: BTreeMap::new(),
            type_aliases: BTreeMap::new(),
            names: BTreeSet::new(),
        };
        let mut sources = Vec::new();
        for file in production_files(project) {
            let Some(syntax) = file.parsed().filter(|syntax| !is_test_only(&syntax.attrs)) else {
                continue;
            };
            index.add_items(file, &syntax.items, &mut file.module_path.clone());
            sources.push(file);
        }
        index.mark_exports(&sources, &libraries);
        index
    }

    fn mark_exports(&mut self, sources: &[&SourceFile], libraries: &BTreeMap<&str, &TargetInfo>) {
        let public_modules = sources
            .iter()
            .flat_map(|file| {
                file.modules
                    .iter()
                    .filter(|module| !module.test_only && module.visibility == Visibility::Public)
                    .map(|module| (file.package.as_str(), module.module_path.as_slice()))
            })
            .collect::<BTreeSet<_>>();
        let public_module = |file: &SourceFile, module: &[String]| {
            libraries.get(file.package.as_str()).is_some_and(|target| {
                (file.path == target.src_path || !file.module_path.is_empty())
                    && (1..=module.len()).all(|end| {
                        public_modules.contains(&(file.package.as_str(), &module[..end]))
                    })
            })
        };
        let mut exported = BTreeSet::new();
        let mut globs = BTreeSet::new();
        for file in sources {
            for import in &file.uses {
                if import.test_only
                    || !import.is_public
                    || !public_module(file, &import.module_path)
                {
                    continue;
                }
                if import.is_glob {
                    for path in candidate_paths(&import.module_path, &rooted_target(import)) {
                        globs.insert((file.package.as_str(), path));
                    }
                    continue;
                }
                let caller = Caller {
                    package: &file.package,
                    module: &import.module_path,
                    test_only: false,
                    is_shadowed: false,
                };
                if let Some(key) = self
                    .symbols
                    .resolve_function(caller, &rooted_target(import))
                {
                    exported.extend(self.free.get(&key).copied());
                }
            }
        }
        for (id, function) in self.functions.iter_mut().enumerate() {
            if function.exported {
                function.exported = public_module(function.file, &function.module)
                    || exported.contains(&id)
                    || globs.contains(&(function.file.package.as_str(), function.module.clone()));
            }
        }
    }

    fn add_items(&mut self, file: &'p SourceFile, items: &'p [Item], module: &mut Vec<String>) {
        for item in items {
            match item {
                Item::Fn(function) if !is_test_only(&function.attrs) => {
                    let key = FunctionSymbolKey {
                        package: file.package.clone(),
                        file: file.scanned_path.clone(),
                        start_line: function.span().start().line.max(1),
                        name: function.sig.ident.to_string(),
                    };
                    let id = self.push(file, module, None, &function.sig, &function.block);
                    self.functions[id].exported =
                        matches!(function.vis, syn::Visibility::Public(_));
                    self.free.insert(key, id);
                }
                Item::Impl(item) if !is_test_only(&item.attrs) => {
                    let Type::Path(owner) = item.self_ty.as_ref() else {
                        continue;
                    };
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
                        let key = (
                            file.package.as_str(),
                            owner.clone(),
                            method.sig.ident.to_string(),
                        );
                        let id = self.push(file, module, Some(owner), &method.sig, &method.block);
                        self.functions[id].exported =
                            matches!(method.vis, syn::Visibility::Public(_));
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
                            let id = self.push(file, module, Some(owner), &method.sig, block);
                            self.functions[id].is_trait_default = true;
                            self.functions[id].exported =
                                matches!(item.vis, syn::Visibility::Public(_));
                        }
                    }
                }
                Item::Type(item) if !is_test_only(&item.attrs) => {
                    if let Type::Path(target) = item.ty.as_ref() {
                        let mut alias = module.clone();
                        alias.push(item.ident.to_string());
                        let path = segments(&target.path);
                        let import = module_imports(file, module, &path).next();
                        let target = match import {
                            Some(import) => imported_path(import, &path),
                            None => path,
                        };
                        self.type_aliases
                            .entry((&file.package, alias))
                            .or_default()
                            .push(target);
                    }
                }
                Item::Mod(item) if !is_test_only(&item.attrs) => {
                    let Some((_, items)) = &item.content else {
                        continue;
                    };
                    module.push(item.ident.to_string());
                    self.add_items(file, items, module);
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
    ) -> usize {
        let id = self.functions.len();
        self.names.insert(signature.ident.to_string());
        let mut local = LocalItems {
            file,
            block: block_range(block),
            imports: Vec::new(),
            functions: Vec::new(),
        };
        local.visit_block(block);
        let nested = local.functions.iter();
        self.functions.push(Function {
            file,
            module: module.to_vec(),
            owner,
            is_trait_default: false,
            exported: false,
            signature,
            block,
            imports: local.imports,
            nested: nested
                .map(|function| function.sig.ident.to_string())
                .collect(),
            enclosing: None,
        });
        for function in local.functions {
            let nested = self.push(file, module, None, &function.sig, &function.block);
            self.functions[nested].enclosing = Some(id);
        }
        id
    }

    pub(super) fn defines(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    pub(super) fn resolve(&self, caller: &Function<'p>, path: &Path) -> Option<usize> {
        let names = rooted_segments(path);
        if self.imports_conflicting_modules(caller, &names) {
            return None;
        }
        if let [name] = names.as_slice() {
            if self
                .enclosing_scopes(caller)
                .any(|scope| scope.nested.contains(name))
            {
                return None;
            }
        }
        let canonical = self.rooted_path(caller, path);
        let key = self.symbols.resolve_function(caller.position(), &canonical);
        if let Some(id) = key.and_then(|key| self.free.get(&key)) {
            return Some(*id);
        }
        let [.., owner, name] = canonical.as_slice() else {
            return None;
        };
        match owner.as_str() {
            "Self" => self.method(caller, caller.owner.as_deref()?, name),
            owner => self.method(caller, owner, name),
        }
    }

    fn imports_conflicting_modules(&self, caller: &Function<'p>, path: &[String]) -> bool {
        let [_, rest @ ..] = path else {
            return false;
        };
        let targets = module_imports(caller.file, &caller.module, path)
            .map(rooted_target)
            .collect::<BTreeSet<_>>();
        if rest.is_empty() || targets.len() < 2 {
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
        let mut path = self.rooted_path(caller, path);
        if path.first().is_some_and(|name| name == ABSOLUTE) {
            path.remove(0);
        }
        path
    }

    fn rooted_path(&self, caller: &Function<'p>, path: &Path) -> Vec<String> {
        let names = rooted_segments(path);
        let mut imports = self
            .enclosing_scopes(caller)
            .flat_map(|scope| &scope.imports)
            .filter(|local| local.block.contains(&path.span().start()))
            .map(|local| &local.import)
            .filter(|import| import.binds(&names))
            .collect::<Vec<_>>();
        imports.extend(module_imports(caller.file, &caller.module, &names).next());
        let is_ambiguous = imports
            .windows(2)
            .any(|imports| imports[0].target != imports[1].target);
        if is_ambiguous {
            return Vec::new();
        }
        let path = match imports.first() {
            Some(import) => imported_path(import, &names),
            None => names,
        };
        let Some((name, owner)) = path.split_last() else {
            return path;
        };
        let package = caller.file.package.as_str();
        let alias = candidate_paths(&caller.module, owner)
            .into_iter()
            .find_map(|owner| self.type_aliases.get(&(package, owner)))
            .or_else(|| {
                let is_absolute = owner.first().is_some_and(|name| name == ABSOLUTE);
                let (name, owner) = owner[usize::from(is_absolute)..].split_first()?;
                let package = self.symbols.package_of_crate(name)?;
                self.type_aliases.get(&(package, owner.to_vec()))
            });
        match alias.map(Vec::as_slice) {
            Some([target]) => target.iter().chain([name]).cloned().collect(),
            _ => path,
        }
    }

    pub(super) fn method(&self, caller: &Function<'p>, owner: &str, name: &str) -> Option<usize> {
        let key = (
            caller.file.package.as_str(),
            owner.to_owned(),
            name.to_owned(),
        );
        match self.methods.get(&key)?.as_slice() {
            [id] => Some(*id),
            _ => None,
        }
    }
}

fn module_imports<'a>(
    file: &'a SourceFile,
    module: &'a [String],
    path: &'a [String],
) -> impl Iterator<Item = &'a UseImport> {
    file.uses.iter().filter(move |import| {
        !import.test_only && import.module_path == module && import.binds(path)
    })
}

fn imported_path(import: &UseImport, path: &[String]) -> Vec<String> {
    let mut target = rooted_target(import);
    target.extend(path.iter().skip(1).cloned());
    target
}

fn block_range(block: &Block) -> Range<LineColumn> {
    let span = block.span();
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
