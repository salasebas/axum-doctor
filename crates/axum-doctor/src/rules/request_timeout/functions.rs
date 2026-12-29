use std::collections::{BTreeMap, BTreeSet};

use syn::spanned::Spanned;
use syn::{Block, ImplItem, Item, Signature, Type};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{ProjectSnapshot, SourceFile};
use crate::route_index::{FunctionSymbolIndex, FunctionSymbolKey};
use crate::rules::production::production_files;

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
}

pub(super) struct FunctionIndex<'p> {
    pub(super) functions: Vec<Function<'p>>,
    symbols: FunctionSymbolIndex,
    free: BTreeMap<FunctionSymbolKey, usize>,
    methods: BTreeMap<(&'p str, String, String), Vec<usize>>,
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
                    self.free.insert(key, self.functions.len());
                    self.push(file, module, None, &function.sig, &function.block);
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
                        self.methods
                            .entry((&file.package, owner.clone(), method.sig.ident.to_string()))
                            .or_default()
                            .push(self.functions.len());
                        self.push(file, module, Some(owner), &method.sig, &method.block);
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
    ) {
        self.names.insert(signature.ident.to_string());
        self.functions.push(Function {
            file,
            module: module.to_vec(),
            owner,
            signature,
            block,
        });
    }

    pub(super) fn resolve(&self, caller: &Function<'_>, path: &[String]) -> Option<usize> {
        let canonical = canonical_path(caller, path);
        let name = canonical.last()?;
        if !self.names.contains(name) {
            return None;
        }
        let key = self
            .symbols
            .resolve_function(&caller.file.package, &caller.module, path);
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

pub(super) fn canonical_path(caller: &Function<'_>, path: &[String]) -> Vec<String> {
    let Some((first, rest)) = path.split_first() else {
        return Vec::new();
    };
    let import = caller.file.uses.iter().find(|import| {
        !import.is_glob && import.module_path == caller.module && import.alias == *first
    });
    match import {
        Some(import) => import.target.iter().chain(rest).cloned().collect(),
        None => path.to_vec(),
    }
}
