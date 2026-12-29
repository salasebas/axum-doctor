use std::collections::{BTreeMap, BTreeSet};
use std::iter::successors;

use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, ImplItem, Item, ItemFn, Signature, TraitItem, Type};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{ProjectSnapshot, SourceFile, SourceSpan, UseImport};
use crate::route_index::{FunctionSymbolIndex, FunctionSymbolKey};
use crate::rules::production::production_files;
use crate::source_index::collect_use_tree;

use super::known_calls::segments;

pub(super) type ParsedFile<'p> = (&'p SourceFile, syn::File);

pub(super) fn parse_production_files(project: &ProjectSnapshot) -> Vec<ParsedFile<'_>> {
    production_files(project)
        .filter_map(|file| Some((file, syn::parse_file(&file.text).ok()?)))
        .filter(|(_, parsed)| !is_test_only(&parsed.attrs))
        .collect()
}

pub(super) struct Function<'p> {
    pub(super) file: &'p SourceFile,
    pub(super) module: Vec<String>,
    pub(super) owner: Option<String>,
    pub(super) signature: &'p Signature,
    pub(super) block: &'p Block,
    imports: Vec<UseImport>,
    nested: BTreeMap<String, usize>,
    enclosing: Option<usize>,
}

pub(super) struct FunctionIndex<'p> {
    pub(super) functions: Vec<Function<'p>>,
    symbols: FunctionSymbolIndex,
    free: BTreeMap<FunctionSymbolKey, usize>,
    methods: BTreeMap<(&'p str, String, String), Vec<usize>>,
    type_aliases: BTreeMap<(&'p str, String), Vec<Vec<String>>>,
    names: BTreeSet<String>,
}

impl<'p> FunctionIndex<'p> {
    pub(super) fn new(project: &'p ProjectSnapshot, files: &'p [ParsedFile<'p>]) -> Self {
        let crates = project
            .workspace
            .selected()
            .flat_map(|package| {
                package
                    .targets
                    .iter()
                    .filter(|target| target.kind.iter().any(|kind| kind.contains("lib")))
                    .map(|target| (target.name.replace('-', "_"), package.name.clone()))
            })
            .collect();
        let mut index = Self {
            functions: Vec::new(),
            symbols: FunctionSymbolIndex::new(&project.source_index).with_crates(crates),
            free: BTreeMap::new(),
            methods: BTreeMap::new(),
            type_aliases: BTreeMap::new(),
            names: BTreeSet::new(),
        };
        for (file, parsed) in files {
            index.add_items(file, &parsed.items, &mut file.module_path.clone());
        }
        index
    }

    fn add_items(&mut self, file: &'p SourceFile, items: &'p [Item], module: &mut Vec<String>) {
        for item in items {
            match item {
                Item::Fn(function) if !is_test_only(&function.attrs) => {
                    let key = FunctionSymbolKey {
                        package: file.package.clone(),
                        file: file.relative_path.clone(),
                        start_line: function.span().start().line.max(1),
                        name: function.sig.ident.to_string(),
                    };
                    let id = self.push(file, module, None, &function.sig, &function.block);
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
                            self.push(file, module, Some(owner), &method.sig, block);
                        }
                    }
                }
                Item::Type(item) if !is_test_only(&item.attrs) => {
                    if let Type::Path(target) = item.ty.as_ref() {
                        let imports = file
                            .uses
                            .iter()
                            .filter(|import| import.module_path == *module);
                        self.type_aliases
                            .entry((&file.package, item.ident.to_string()))
                            .or_default()
                            .push(imported_path(imports, &segments(&target.path)));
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
            imports: Vec::new(),
            functions: Vec::new(),
        };
        local.visit_block(block);
        self.functions.push(Function {
            file,
            module: module.to_vec(),
            owner,
            signature,
            block,
            imports: local.imports,
            nested: BTreeMap::new(),
            enclosing: None,
        });
        for function in local.functions {
            let nested = self.push(file, module, None, &function.sig, &function.block);
            self.functions[nested].enclosing = Some(id);
            let name = function.sig.ident.to_string();
            self.functions[id].nested.insert(name, nested);
        }
        id
    }

    pub(super) fn resolve(&self, caller: &Function<'p>, path: &[String]) -> Option<usize> {
        let canonical = self.canonical_path(caller, path);
        let name = canonical.last()?;
        if !self.names.contains(name) {
            return None;
        }
        if let [name] = path {
            let nested = self
                .enclosing_scopes(caller)
                .find_map(|scope| scope.nested.get(name));
            if nested.is_some() {
                return nested.copied();
            }
        }
        let key = self
            .symbols
            .resolve_function(&caller.file.package, &caller.module, &canonical);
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

    pub(super) fn canonical_path(&self, caller: &Function<'p>, path: &[String]) -> Vec<String> {
        let local = self
            .enclosing_scopes(caller)
            .flat_map(|scope| &scope.imports);
        let module = caller
            .file
            .uses
            .iter()
            .filter(|import| import.module_path == caller.module);
        let path = imported_path(local.chain(module), path);
        let [.., owner, name] = path.as_slice() else {
            return path;
        };
        let key = (caller.file.package.as_str(), owner.clone());
        match self.type_aliases.get(&key).map(Vec::as_slice) {
            Some([target]) => target.iter().chain([name]).cloned().collect(),
            _ => path,
        }
    }

    fn enclosing_scopes<'a>(
        &'a self,
        function: &'a Function<'p>,
    ) -> impl Iterator<Item = &'a Function<'p>> {
        successors(Some(function), |function| {
            function.enclosing.map(|id| &self.functions[id])
        })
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

fn imported_path<'a>(
    mut imports: impl Iterator<Item = &'a UseImport>,
    path: &[String],
) -> Vec<String> {
    let Some((first, rest)) = path.split_first() else {
        return Vec::new();
    };
    match imports.find(|import| !import.is_glob && !import.test_only && import.alias == *first) {
        Some(import) => import.target.iter().chain(rest).cloned().collect(),
        None => path.to_vec(),
    }
}

struct LocalItems<'p> {
    file: &'p SourceFile,
    imports: Vec<UseImport>,
    functions: Vec<&'p ItemFn>,
}

impl<'p> Visit<'p> for LocalItems<'p> {
    fn visit_item(&mut self, item: &'p Item) {
        match item {
            Item::Fn(function) if !is_test_only(&function.attrs) => self.functions.push(function),
            Item::Use(item) if !is_test_only(&item.attrs) => collect_use_tree(
                &item.tree,
                &mut Vec::new(),
                &[],
                false,
                false,
                SourceSpan::new(self.file.relative_path.clone(), 1, 1),
                &mut self.imports,
            ),
            _ => {}
        }
    }
}
