use std::collections::{BTreeMap, BTreeSet};
use std::iter::successors;
use std::ops::Range;

use proc_macro2::LineColumn;
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
    Block, GenericArgument, GenericParam, Generics, ImplItem, Item, ItemFn, Path, PathArguments,
    Signature, Stmt, TraitItem, Type,
};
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
    pub(super) signature: &'p Signature,
    pub(super) block: &'p Block,
    imports: Vec<LocalImport>,
    local_modules: Vec<(Range<LineColumn>, syn::Ident)>,
    nested: BTreeMap<String, usize>,
    enclosing: Option<usize>,
}

impl Function<'_> {
    fn position(&self) -> Caller<'_> {
        Caller {
            package: &self.file.package,
            module: &self.module,
            is_shadowed: false,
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

enum ExtractorKind {
    PartsOnly,
    MayReadBody,
}

pub(super) struct FunctionIndex<'p> {
    pub(super) functions: Vec<Function<'p>>,
    symbols: FunctionSymbolIndex,
    free: BTreeMap<FunctionSymbolKey, usize>,
    methods: BTreeMap<(&'p str, String, String), Vec<usize>>,
    type_aliases: BTreeMap<(&'p str, Vec<String>), Vec<Vec<String>>>,
    extractors: BTreeMap<(&'p str, Vec<String>), ExtractorKind>,
    names: BTreeSet<String>,
}

impl<'p> FunctionIndex<'p> {
    pub(super) fn new(project: &'p ProjectSnapshot) -> Self {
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
            extractors: BTreeMap::new(),
            names: BTreeSet::new(),
        };
        let mut libraries = BTreeMap::<_, Vec<_>>::new();
        for file in project.source_index.production_files() {
            if file.target == SourceTarget::Library {
                libraries
                    .entry(file.package.as_str())
                    .or_default()
                    .push(file);
            }
        }
        let exports = libraries
            .into_iter()
            .map(|(package, files)| (package, Exports::library(&files)))
            .collect::<BTreeMap<_, _>>();
        let private = BTreeMap::new();
        for file in project.source_index.production_files() {
            let public = if file.target == SourceTarget::Library {
                &exports
            } else {
                &private
            };
            if let Some(syntax) = file.parsed() {
                index.add_items(public, file, &syntax.items, &mut file.module_path.clone());
            }
        }
        index
    }

    fn add_items(
        &mut self,
        exports: &BTreeMap<&str, Exports>,
        file: &'p SourceFile,
        items: &'p [Item],
        module: &mut Vec<String>,
    ) {
        let private = Exports::default();
        let public = exports.get(file.package.as_str()).unwrap_or(&private);
        for item in items {
            match item {
                Item::Fn(function) if !is_test_only(&function.attrs) => {
                    let key = FunctionSymbolKey {
                        package: file.package.clone(),
                        file: file.scanned_path.clone(),
                        start: function_start(function).start(),
                    };
                    let id = self.push(file, module, None, &function.sig, &function.block);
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
                            .package_of_crate(root)
                            .and_then(|package| exports.get(package))
                            .is_some_and(|library| library.contains(path))
                    });
                    self.index_extractor(file, module, item, owner);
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
                            let id = self.push(file, module, Some(owner), &method.sig, block);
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
    ) -> usize {
        let id = self.functions.len();
        self.names.insert(signature.ident.to_string());
        let mut local = LocalItems {
            file,
            block: block_range(block),
            imports: Vec::new(),
            modules: Vec::new(),
            functions: Vec::new(),
        };
        syn::visit::visit_block(&mut local, block);
        self.functions.push(Function {
            file,
            module: module.to_vec(),
            owner,
            is_trait_default: false,
            exported: false,
            signature,
            block,
            imports: local.imports,
            local_modules: local.modules,
            nested: BTreeMap::new(),
            enclosing: None,
        });
        for function in local.functions {
            let nested = self.push(file, module, None, &function.sig, &function.block);
            self.functions[nested].enclosing = Some(id);
            self.functions[id]
                .nested
                .insert(function.sig.ident.to_string(), nested);
        }
        id
    }

    pub(super) fn defines(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    pub(super) fn nested(&self, caller: &Function<'p>, path: &Path) -> Option<usize> {
        if path.leading_colon.is_some() || path.segments.len() != 1 {
            return None;
        }
        let name = path.segments.first()?.ident.to_string();
        self.enclosing_scopes(caller)
            .find_map(|scope| scope.nested.get(&name).copied())
    }

    pub(super) fn client_target(&self, caller: &Function<'p>, path: &Path) -> CallTarget {
        let Some(first) = path.segments.first() else {
            return CallTarget::Ambiguous;
        };
        let name = first.ident.unraw();
        let position = path_start(path);
        let relative = path.leading_colon.is_none()
            && !matches!(
                name.to_string().as_str(),
                "crate" | "self" | "super" | "Self"
            );
        if relative
            && path.segments.len() > 1
            && self
                .enclosing_scopes(caller)
                .flat_map(|scope| &scope.local_modules)
                .any(|(block, module)| block.contains(&position) && module.unraw() == name)
        {
            return CallTarget::Ambiguous;
        }
        let nested = self.nested(caller, path);
        let mut glob = false;
        if relative {
            for import in self.imports_at(caller, position) {
                glob |= import.is_glob;
                if name == import.alias.trim_start_matches("r#")
                    && (nested.is_some() || first.ident != import.alias)
                {
                    return CallTarget::Ambiguous;
                }
            }
        }
        if let Some(id) = nested {
            let block = self.functions[id].block;
            let direct = caller.block.stmts.iter().any(|stmt| {
                matches!(stmt, Stmt::Item(Item::Fn(item)) if std::ptr::eq(item.block.as_ref(), block))
            });
            return if direct && !glob {
                CallTarget::Local(id)
            } else {
                CallTarget::Ambiguous
            };
        }
        match self.module_target(caller, path) {
            CallTarget::Local(_) if glob => CallTarget::Ambiguous,
            target => target,
        }
    }

    fn index_extractor(
        &mut self,
        file: &'p SourceFile,
        module: &[String],
        item: &syn::ItemImpl,
        owner: &syn::TypePath,
    ) {
        let Some((None, trait_path, _)) = &item.trait_ else {
            return;
        };
        if owner.qself.is_some() {
            return;
        }
        let path = module_path(file, module, trait_path).join("::");
        let kind = match path.trim_start_matches("::") {
            "axum::extract::FromRequest" | "axum_core::extract::FromRequest" => {
                ExtractorKind::MayReadBody
            }
            "axum::extract::FromRequestParts" | "axum_core::extract::FromRequestParts"
                if unspecialized_owner(&owner.path, &item.generics) =>
            {
                ExtractorKind::PartsOnly
            }
            _ => return,
        };
        let target = module_path(file, module, &owner.path);
        if let Some(target) = candidate_paths(module, &target).into_iter().next() {
            let key = (file.package.as_str(), target);
            match kind {
                ExtractorKind::PartsOnly => {
                    self.extractors.entry(key).or_insert(kind);
                }
                ExtractorKind::MayReadBody => {
                    self.extractors.insert(key, kind);
                }
            }
        }
    }

    pub(super) fn is_parts_extractor(&self, scope: &Function<'_>, path: &[String]) -> bool {
        let kind = candidate_paths(&scope.module, path)
            .into_iter()
            .find_map(|path| self.extractors.get(&(scope.file.package.as_str(), path)));
        matches!(kind, Some(ExtractorKind::PartsOnly))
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
        let canonical = self.rooted_path(caller, path);
        let keys = self
            .symbols
            .function_candidates(caller.position(), &canonical);
        if !keys.is_empty() {
            return keys
                .into_iter()
                .filter_map(|key| self.free.get(&key).copied())
                .collect();
        }
        let [prefix @ .., owner, name] = canonical.as_slice() else {
            return Vec::new();
        };
        let Some(package) = self.symbols.module_package(caller.position(), prefix) else {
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
            .get(&(package, owner.clone(), name.clone()))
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
        let mut path = self.rooted_path(caller, path);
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

    fn rooted_path(&self, caller: &Function<'p>, path: &Path) -> Vec<String> {
        let names = rooted_segments(path);
        let mut binding: Option<&UseImport> = None;
        for import in self
            .imports_at(caller, path_start(path))
            .filter(|import| import.binds(&names))
            .chain(module_imports(caller.file, &caller.module, &names).take(1))
        {
            if binding.is_some_and(|other| other.target != import.target) {
                return Vec::new();
            }
            binding.get_or_insert(import);
        }
        let path = match binding {
            Some(import) => imported_path(import, &names),
            None => names,
        };
        let Some((name, owner)) = path.split_last() else {
            return path;
        };
        if owner.is_empty() || self.type_aliases.is_empty() {
            return path;
        }
        let package = caller.file.package.as_str();
        let alias = candidate_paths(&caller.module, owner)
            .into_iter()
            .find_map(|owner| self.type_aliases.get(&(package, owner)))
            .or_else(|| {
                let is_absolute = owner.first().is_some_and(|name| name == ABSOLUTE);
                let (root, owner) = owner.split_at_checked(1 + usize::from(is_absolute))?;
                let package = self.symbols.package_of_crate(root.last()?)?;
                if self.symbols.module_package(caller.position(), root)? != package {
                    return None;
                }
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

fn unspecialized_owner(path: &Path, generics: &Generics) -> bool {
    let mut seen = BTreeSet::new();
    path.segments.iter().all(|part| match &part.arguments {
        PathArguments::None => true,
        PathArguments::Parenthesized(_) => false,
        PathArguments::AngleBracketed(args) => args.args.iter().all(|arg| {
            let parameter = generics.params.iter().position(|param| match (arg, param) {
                (GenericArgument::Lifetime(arg), GenericParam::Lifetime(param)) => {
                    arg.ident == param.lifetime.ident
                }
                (GenericArgument::Type(Type::Path(arg)), GenericParam::Type(param)) => {
                    arg.qself.is_none() && arg.path.is_ident(&param.ident)
                }
                (GenericArgument::Type(Type::Path(arg)), GenericParam::Const(param)) => {
                    arg.qself.is_none() && arg.path.is_ident(&param.ident)
                }
                _ => false,
            });
            parameter.is_some_and(|index| seen.insert(index))
        }),
    })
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

pub(super) fn path_start(path: &Path) -> LineColumn {
    if let Some(colon) = path.leading_colon {
        return colon.spans[0].start();
    }
    path.segments
        .first()
        .map_or_else(|| path.span(), |segment| segment.ident.span())
        .start()
}

pub(super) fn block_range(block: &Block) -> Range<LineColumn> {
    let span = block.brace_token.span.join();
    span.start()..span.end()
}

struct LocalItems<'p> {
    file: &'p SourceFile,
    block: Range<LineColumn>,
    imports: Vec<LocalImport>,
    modules: Vec<(Range<LineColumn>, syn::Ident)>,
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
            Item::Mod(module) => self
                .modules
                .push((self.block.clone(), module.ident.clone())),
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
