use std::collections::{BTreeMap, BTreeSet};

use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Block, ImplItem, Item, ItemFn, Path, Signature, TraitItem, Type};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{ProjectSnapshot, SourceFile, UseImport};
use crate::route_index::{candidate_paths, FunctionSymbolIndex, FunctionSymbolKey};

use super::known_calls::segments;
use super::production_code::ParsedFile;

pub(super) struct Function<'p> {
    pub(super) file: &'p SourceFile,
    pub(super) module: Vec<String>,
    pub(super) owner: Option<String>,
    pub(super) is_trait_default: bool,
    pub(super) signature: &'p Signature,
    pub(super) block: &'p Block,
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
                            let id = self.push(file, module, Some(owner), &method.sig, block);
                            self.functions[id].is_trait_default = true;
                        }
                    }
                }
                Item::Type(item) if !is_test_only(&item.attrs) => {
                    if let Type::Path(target) = item.ty.as_ref() {
                        let mut alias = module.clone();
                        alias.push(item.ident.to_string());
                        let path = segments(&target.path);
                        let target = match module_import(file, module, &path) {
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
        self.functions.push(Function {
            file,
            module: module.to_vec(),
            owner,
            is_trait_default: false,
            signature,
            block,
        });
        let mut nested = NestedFunctions(Vec::new());
        nested.visit_block(block);
        for function in nested.0 {
            self.push(file, module, None, &function.sig, &function.block);
        }
        id
    }

    pub(super) fn resolve(&self, caller: &Function<'_>, path: &Path) -> Option<usize> {
        let canonical = self.canonical_path(caller, path);
        let name = canonical.last()?;
        if !self.names.contains(name) {
            return None;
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

    pub(super) fn canonical_path(&self, caller: &Function<'_>, path: &Path) -> Vec<String> {
        let names = segments(path);
        let path = match module_import(caller.file, &caller.module, &names) {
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
                let (name, owner) = owner.split_first()?;
                let package = self.symbols.package_of_crate(name)?;
                self.type_aliases.get(&(package, owner.to_vec()))
            });
        match alias.map(Vec::as_slice) {
            Some([target]) => target.iter().chain([name]).cloned().collect(),
            _ => path,
        }
    }

    pub(super) fn method(&self, caller: &Function<'_>, owner: &str, name: &str) -> Option<usize> {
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

fn module_import<'a>(
    file: &'a SourceFile,
    module: &[String],
    path: &[String],
) -> Option<&'a UseImport> {
    file.uses.iter().find(|import| {
        !import.is_glob
            && !import.test_only
            && import.module_path == module
            && path.first() == Some(&import.alias)
    })
}

fn imported_path(import: &UseImport, path: &[String]) -> Vec<String> {
    import
        .target
        .iter()
        .chain(path.iter().skip(1))
        .cloned()
        .collect()
}

struct NestedFunctions<'p>(Vec<&'p ItemFn>);

impl<'p> Visit<'p> for NestedFunctions<'p> {
    fn visit_item(&mut self, item: &'p Item) {
        if let Item::Fn(function) = item {
            self.0.push(function);
        }
    }
}
