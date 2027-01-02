use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use proc_macro2::LineColumn;
use syn::visit::Visit;
use syn::{Attribute, Block, Expr, Item, ItemImpl, ItemStruct, Path, Stmt, Type, Visibility};
use web_doctor_core::rust_rules::{is_conditional, is_test_only};
use web_doctor_engine::functions::Function;
use web_doctor_engine::model::{SourceFile, SourceTarget, WorkspaceInfo};
use web_doctor_engine::resolution::{rooted_segments, ABSOLUTE};
use web_doctor_engine::source_index::imports_of;
use web_doctor_engine::visit_production_code;

use super::macros::{can_be_rewritten, is_actix_macro};

const MAX_STEPS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Namespace {
    Macro,
    Type,
    Value,
}

pub(super) type ScopeId = usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Name {
    Item(ScopeId, Vec<String>),
    External(Vec<String>),
    PossiblyExternal(Vec<String>),
}

#[derive(Debug, Default)]
pub(super) struct Meanings {
    pub(super) names: Vec<Name>,
    pub(super) may_be_generated: bool,
    pub(super) is_cut_short: bool,
}

#[derive(Clone, Copy)]
pub(super) enum ItemKind<'a> {
    Function(usize),
    Constant { value: &'a Expr, ty: &'a Type },
    Struct(&'a ItemStruct),
    Alias(&'a Type),
    Trait,
    OtherType,
    Module,
}

#[derive(Clone, Copy)]
pub(super) struct Declared<'a> {
    pub(super) kind: ItemKind<'a>,
    is_private: bool,
    is_conditional: bool,
}

struct Import {
    alias: String,
    target: Vec<String>,
    is_glob: bool,
    is_type_only: bool,
    is_private: bool,
    is_conditional: bool,
}

pub(super) struct Scope<'a> {
    pub(super) target: &'a SourceTarget,
    pub(super) module: Vec<String>,
    parent: Option<ScopeId>,
    imports: Vec<Import>,
    items: HashMap<String, Vec<Declared<'a>>>,
    has_generated_items: bool,
}

pub(super) struct Implementation<'a> {
    pub(super) scope: ScopeId,
    pub(super) file: &'a SourceFile,
    pub(super) syntax: &'a ItemImpl,
}

#[derive(Clone)]
enum Source {
    Module(ScopeId),
    External(Vec<String>),
}

#[derive(Default)]
struct Sources {
    found: Vec<Source>,
    is_cut_short: bool,
}

type FileId = *const SourceFile;
type Globs = HashMap<*const Import, Rc<Sources>>;
type Resolved = HashMap<(ScopeId, Vec<String>, Namespace), Rc<Meanings>>;

pub(super) struct Names<'a> {
    scopes: Vec<Scope<'a>>,
    modules: HashMap<&'a SourceTarget, HashMap<Vec<String>, ScopeId>>,
    blocks: HashMap<FileId, Vec<(Range<LineColumn>, ScopeId)>>,
    libraries: HashMap<&'a str, Vec<&'a SourceTarget>>,
    crates: HashMap<&'a SourceTarget, HashSet<String>>,
    pub(super) implementations: Vec<Implementation<'a>>,
    resolved: RefCell<Resolved>,
    globs: RefCell<Globs>,
}

pub(super) struct FunctionIds(HashMap<(FileId, LineColumn), usize>);

impl FunctionIds {
    fn new(functions: &[Function<'_>]) -> Self {
        let ids = functions.iter().enumerate();
        Self(
            ids.map(|(id, function)| ((file_id(function.file), block_start(function.block)), id))
                .collect(),
        )
    }

    pub(super) fn get(&self, file: &SourceFile, block: &Block) -> Option<usize> {
        self.0.get(&(file_id(file), block_start(block))).copied()
    }
}

impl<'a> Names<'a> {
    pub(super) fn new(
        files: impl Iterator<Item = &'a SourceFile>,
        functions: &[Function<'a>],
        workspace: &WorkspaceInfo,
    ) -> (Self, FunctionIds) {
        let ids = FunctionIds::new(functions);
        let mut names = Self {
            scopes: Vec::new(),
            modules: HashMap::new(),
            blocks: HashMap::new(),
            libraries: HashMap::new(),
            crates: HashMap::new(),
            implementations: Vec::new(),
            resolved: RefCell::default(),
            globs: RefCell::default(),
        };
        for file in files {
            if let SourceTarget::Library { name, .. } = &file.target {
                let targets = names.libraries.entry(name).or_default();
                if !targets.contains(&&file.target) {
                    targets.push(&file.target);
                }
            }
            names.crates.entry(&file.target).or_insert_with(|| {
                let package = workspace.package(&file.package);
                let dependencies = package.map(|package| package.direct_dependencies.iter());
                let dependencies = dependencies.into_iter().flatten();
                dependencies
                    .map(|name| name.replace('-', "_"))
                    .chain(["alloc", "core", "std"].map(str::to_owned))
                    .collect()
            });
            if let Some(syntax) = file.parsed() {
                let items = syntax.items.iter();
                names.add_module(file, &mut file.module_path.clone(), items, &ids);
            }
        }
        for function in functions {
            let module = names.module(&function.file.target, &function.module);
            BlockItems {
                names: &mut names,
                ids: &ids,
                file: function.file,
                module,
            }
            .visit_block(function.block);
        }
        (names, ids)
    }

    fn module(&mut self, target: &'a SourceTarget, path: &[String]) -> ScopeId {
        let modules = self.modules.entry(target).or_default();
        if let Some(id) = modules.get(path) {
            return *id;
        }
        let id = self.scopes.len();
        modules.insert(path.to_vec(), id);
        self.scopes.push(Scope::new(target, path.to_vec(), None));
        id
    }

    fn add_module(
        &mut self,
        file: &'a SourceFile,
        path: &mut Vec<String>,
        items: impl Iterator<Item = &'a Item>,
        ids: &FunctionIds,
    ) {
        let scope = self.module(&file.target, path);
        for item in items {
            self.add_item(scope, file, item, ids);
            if let Item::Mod(module) = item {
                let content = module.content.as_ref();
                if let Some((_, items)) = content.filter(|_| !is_test_only(&module.attrs)) {
                    path.push(module.ident.to_string());
                    self.add_module(file, path, items.iter(), ids);
                    path.pop();
                }
            }
        }
    }

    fn add_item(&mut self, id: ScopeId, file: &'a SourceFile, item: &'a Item, ids: &FunctionIds) {
        let scope = &mut self.scopes[id];
        let (name, kind, attributes, visibility) = match item {
            Item::Use(item) if !is_test_only(&item.attrs) => {
                let imports = imports_of(item, &[], false, file.span_at(1, 1));
                scope.imports.extend(imports.into_iter().map(|import| {
                    let mut target = import.target;
                    if import.is_absolute {
                        target.insert(0, ABSOLUTE.to_owned());
                    }
                    Import {
                        alias: import.alias,
                        target,
                        is_glob: import.is_glob,
                        is_type_only: import.type_only,
                        is_private: is_private(&item.vis),
                        is_conditional: is_conditional(&item.attrs),
                    }
                }));
                return;
            }
            Item::Macro(item) => {
                scope.has_generated_items |= item.ident.is_none() && !is_test_only(&item.attrs);
                return;
            }
            Item::Impl(item) if !is_test_only(&item.attrs) => {
                self.implementations.push(Implementation {
                    scope: id,
                    file,
                    syntax: item,
                });
                return;
            }
            Item::Fn(item) => {
                let Some(function) = ids.get(file, &item.block) else {
                    return;
                };
                let kind = ItemKind::Function(function);
                (&item.sig.ident, kind, &item.attrs, &item.vis)
            }
            Item::Const(item) => {
                let kind = ItemKind::Constant {
                    value: &item.expr,
                    ty: &item.ty,
                };
                (&item.ident, kind, &item.attrs, &item.vis)
            }
            Item::Static(item) => {
                let kind = ItemKind::Constant {
                    value: &item.expr,
                    ty: &item.ty,
                };
                (&item.ident, kind, &item.attrs, &item.vis)
            }
            Item::Struct(item) => (&item.ident, ItemKind::Struct(item), &item.attrs, &item.vis),
            Item::Type(item) => (
                &item.ident,
                ItemKind::Alias(&item.ty),
                &item.attrs,
                &item.vis,
            ),
            Item::Trait(item) => (&item.ident, ItemKind::Trait, &item.attrs, &item.vis),
            Item::Enum(item) => (&item.ident, ItemKind::OtherType, &item.attrs, &item.vis),
            Item::Union(item) => (&item.ident, ItemKind::OtherType, &item.attrs, &item.vis),
            Item::Mod(item) => (&item.ident, ItemKind::Module, &item.attrs, &item.vis),
            _ => return,
        };
        if !is_test_only(attributes) {
            scope.declare(name.to_string(), kind, attributes, visibility);
        }
    }

    pub(super) fn scope(&self, id: ScopeId) -> &Scope<'a> {
        &self.scopes[id]
    }

    pub(super) fn scope_at(
        &self,
        file: &SourceFile,
        module: &[String],
        position: LineColumn,
    ) -> Option<ScopeId> {
        let blocks = self.blocks.get(&file_id(file)).into_iter().flatten();
        blocks
            .filter(|(block, _)| block.contains(&position))
            .max_by_key(|(block, _)| block.start)
            .map(|(_, scope)| *scope)
            .or_else(|| self.modules.get(&file.target)?.get(module).copied())
    }

    pub(super) fn resolve(
        &self,
        scope: ScopeId,
        path: &[String],
        namespace: Namespace,
    ) -> Rc<Meanings> {
        let key = (scope, path.to_vec(), namespace);
        if let Some(known) = self.resolved.borrow().get(&key) {
            return Rc::clone(known);
        }
        let mut search = Search {
            names: self,
            namespace,
            seen: Vec::new(),
            steps: 0,
            may_be_generated: false,
            is_cut_short: false,
        };
        let mut found = search.path(scope, path, None);
        if search.is_cut_short {
            found.names.clear();
        }
        let meanings = Rc::new(Meanings {
            is_cut_short: search.is_cut_short,
            may_be_generated: search.may_be_generated
                && found.names.iter().all(Name::is_possibly_external),
            names: found.names,
        });
        self.resolved.borrow_mut().insert(key, Rc::clone(&meanings));
        meanings
    }
}

impl<'a> Scope<'a> {
    fn new(target: &'a SourceTarget, module: Vec<String>, parent: Option<ScopeId>) -> Self {
        Self {
            target,
            module,
            parent,
            imports: Vec::new(),
            items: HashMap::new(),
            has_generated_items: false,
        }
    }

    fn declare(
        &mut self,
        name: String,
        kind: ItemKind<'a>,
        attributes: &[Attribute],
        visibility: &Visibility,
    ) {
        self.items.entry(name).or_default().push(Declared {
            kind,
            is_private: is_private(visibility) && !can_be_rewritten(attributes),
            is_conditional: is_conditional(attributes),
        });
    }

    pub(super) fn items(&self, name: &str) -> impl Iterator<Item = ItemKind<'a>> + '_ {
        let items = self.items.get(name).into_iter().flatten();
        items.map(|item| item.kind)
    }

    fn is_visible_from(&self, viewer: &Scope<'_>) -> bool {
        viewer.target == self.target && viewer.module.starts_with(&self.module)
    }
}

impl Name {
    fn is_possibly_external(&self) -> bool {
        matches!(self, Self::PossiblyExternal(_))
    }

    fn into_possibly_external(self) -> Self {
        match self {
            Self::External(path) => Self::PossiblyExternal(path),
            name => name,
        }
    }

    fn into_external(self) -> Self {
        match self {
            Self::PossiblyExternal(path) => Self::External(path),
            name => name,
        }
    }

    pub(super) fn external(&self) -> Option<&[String]> {
        match self {
            Self::External(path) | Self::PossiblyExternal(path) => Some(path),
            Self::Item(..) => None,
        }
    }
}

impl ItemKind<'_> {
    fn is_in(self, namespace: Namespace) -> bool {
        match self {
            Self::Function(_) | Self::Constant { .. } => namespace == Namespace::Value,
            Self::Struct(item) => match namespace {
                Namespace::Type => true,
                Namespace::Value => !matches!(item.fields, syn::Fields::Named(_)),
                Namespace::Macro => false,
            },
            Self::Alias(_) | Self::Trait | Self::OtherType | Self::Module => {
                namespace == Namespace::Type
            }
        }
    }
}

#[derive(Default)]
struct Found {
    names: Vec<Name>,
    is_certain: bool,
}

impl Found {
    fn add(&mut self, names: impl IntoIterator<Item = Name>) {
        for name in names {
            if !self.names.contains(&name) {
                self.names.push(name);
            }
        }
    }
}

struct Search<'s, 'a> {
    names: &'s Names<'a>,
    namespace: Namespace,
    seen: Vec<(ScopeId, Vec<String>)>,
    steps: usize,
    may_be_generated: bool,
    is_cut_short: bool,
}

impl Search<'_, '_> {
    fn path(&mut self, from: ScopeId, path: &[String], through: Option<&Import>) -> Found {
        let Some((first, rest)) = path.split_first() else {
            return Found::default();
        };
        let Scope { target, module, .. } = &self.names.scopes[from];
        let mut module = module.as_slice();
        let mut rest = match first.as_str() {
            ABSOLUTE => return self.in_crates(from, rest),
            "crate" => return self.in_module(from, target, &[], rest),
            "self" => rest,
            "super" => path,
            _ => return self.relative(from, path, through),
        };
        while rest.first().is_some_and(|name| name == "super") {
            let Some((_, parent)) = module.split_last() else {
                return Found::default();
            };
            (module, rest) = (parent, &rest[1..]);
        }
        self.in_module(from, target, module, rest)
    }

    fn relative(&mut self, from: ScopeId, path: &[String], through: Option<&Import>) -> Found {
        let mut found = Found::default();
        let mut next = Some(from);
        while let Some(scope) = next {
            let level = self.in_scope(from, scope, path, through);
            found.add(level.names);
            if level.is_certain {
                found.is_certain = true;
                return found;
            }
            next = self.names.scopes[scope].parent;
        }
        if found.names.iter().all(Name::is_possibly_external) {
            let crates = self.in_crates(from, path);
            found.add(crates.names);
            found.is_certain = crates.is_certain;
        }
        found
    }

    fn in_module(
        &mut self,
        from: ScopeId,
        target: &SourceTarget,
        module: &[String],
        path: &[String],
    ) -> Found {
        let modules = self.names.modules.get(target);
        match modules.and_then(|modules| modules.get(module)) {
            Some(scope) if !path.is_empty() => self.in_scope(from, *scope, path, None),
            _ => Found::default(),
        }
    }

    fn in_scope(
        &mut self,
        from: ScopeId,
        id: ScopeId,
        path: &[String],
        through: Option<&Import>,
    ) -> Found {
        let mut found = Found::default();
        let key = (id, path.to_vec());
        self.steps += 1;
        if self.steps > MAX_STEPS {
            self.is_cut_short = true;
            return found;
        }
        if self.seen.contains(&key) {
            return found;
        }
        self.seen.push(key);
        let names = self.names;
        let scope = &names.scopes[id];
        let sees_private = scope.is_visible_from(&names.scopes[from]);
        let is_usable = |import: &&Import| {
            (sees_private || !import.is_private)
                && !through.is_some_and(|other| std::ptr::eq(other, *import))
        };
        self.declared(from, id, path, &mut found);
        self.imported(id, path, &is_usable, &mut found);
        let crates = names.crates.get(scope.target);
        let is_crate = path.len() > 1 && crates.is_some_and(|names| names.contains(&path[0]));
        if !found.is_certain && !is_crate {
            self.globbed(id, path, &is_usable, &mut found);
        }
        if let ([name], true) = (path, scope.has_generated_items) {
            self.may_be_generated |= found.names.is_empty() && !scope.items.contains_key(name);
        }
        self.seen.pop();
        found
    }

    fn declared(&mut self, from: ScopeId, id: ScopeId, path: &[String], found: &mut Found) {
        let names = self.names;
        let scope = &names.scopes[id];
        let sees_private = scope.is_visible_from(&names.scopes[from]);
        let (first, rest) = (&path[0], &path[1..]);
        let items = scope.items.get(first).into_iter().flatten();
        let mut has_module = false;
        for item in items.filter(|item| sees_private || !item.is_private) {
            let in_path = match (item.kind, rest) {
                (kind, []) if kind.is_in(self.namespace) => vec![Name::Item(id, path.to_vec())],
                (_, []) => continue,
                (ItemKind::Module, _) => {
                    if std::mem::replace(&mut has_module, true) {
                        continue;
                    }
                    self.in_child(from, id, first, rest).names
                }
                (ItemKind::Alias(Type::Path(alias)), _) => {
                    let target = [rooted_segments(&alias.path).as_slice(), rest].concat();
                    self.path(id, &target, None).names
                }
                (ItemKind::Struct(_) | ItemKind::Trait | ItemKind::OtherType, _) => {
                    vec![Name::Item(id, path.to_vec())]
                }
                _ => continue,
            };
            found.add(in_path);
            found.is_certain |= !item.is_conditional;
        }
        if !has_module && !rest.is_empty() && scope.parent.is_none() {
            let child = self.in_child(from, id, first, rest);
            found.is_certain |= !child.names.is_empty();
            found.add(child.names);
        }
    }

    fn in_child(&mut self, from: ScopeId, id: ScopeId, name: &String, rest: &[String]) -> Found {
        let scope = &self.names.scopes[id];
        let child = [scope.module.as_slice(), std::slice::from_ref(name)].concat();
        self.in_module(from, scope.target, &child, rest)
    }

    fn imported(
        &mut self,
        id: ScopeId,
        path: &[String],
        is_usable: &dyn Fn(&&Import) -> bool,
        found: &mut Found,
    ) {
        let (first, rest) = (&path[0], &path[1..]);
        let imports = self.names.scopes[id].imports.iter();
        for import in imports.filter(|import| !import.is_glob && import.alias == *first) {
            let is_other_namespace =
                import.is_type_only && rest.is_empty() && self.namespace != Namespace::Type;
            if is_other_namespace || !is_usable(&import) {
                continue;
            }
            let target = [import.target.as_slice(), rest].concat();
            let mut target = self.path(id, &target, Some(import));
            target.names.retain(|name| self.is_in_namespace(name));
            let has_meaning = !target.names.is_empty() || !rest.is_empty();
            found.is_certain |= has_meaning && !import.is_conditional;
            found.add(target.names.into_iter().map(Name::into_external));
        }
    }

    fn globbed(
        &mut self,
        id: ScopeId,
        path: &[String],
        is_usable: &dyn Fn(&&Import) -> bool,
        found: &mut Found,
    ) {
        let imports = self.names.scopes[id].imports.iter();
        for import in imports.filter(|import| import.is_glob) {
            if !is_usable(&import) {
                continue;
            }
            let sources = self.sources_of(id, import);
            self.is_cut_short |= sources.is_cut_short;
            for source in &sources.found {
                let names = match source {
                    Source::Module(module) => self.in_scope(id, *module, path, None).names,
                    Source::External(root) => {
                        vec![Name::PossiblyExternal([root.as_slice(), path].concat())]
                    }
                };
                let usable: Vec<_> = names
                    .into_iter()
                    .filter(|name| self.is_in_namespace(name))
                    .map(Name::into_possibly_external)
                    .collect();
                let is_item = |name: &Name| matches!(name, Name::Item(..));
                found.is_certain |= !import.is_conditional && usable.iter().any(is_item);
                found.add(usable);
            }
        }
    }

    fn sources_of(&mut self, id: ScopeId, import: &Import) -> Rc<Sources> {
        let key = std::ptr::from_ref(import);
        if let Some(known) = self.names.globs.borrow().get(&key) {
            return Rc::clone(known);
        }
        self.names.globs.borrow_mut().insert(key, Rc::default());
        let mut search = Search {
            names: self.names,
            namespace: Namespace::Type,
            seen: Vec::new(),
            steps: 0,
            may_be_generated: false,
            is_cut_short: false,
        };
        let found = match search.module_named(id, &import.target) {
            Some(module) => vec![Source::Module(module)],
            None => {
                let found = search.path(id, &import.target, Some(import));
                let names = found.names.into_iter();
                names.filter_map(|name| self.source(name)).collect()
            }
        };
        let sources = Rc::new(Sources {
            found,
            is_cut_short: search.is_cut_short,
        });
        self.names
            .globs
            .borrow_mut()
            .insert(key, Rc::clone(&sources));
        sources
    }

    fn module_named(&self, from: ScopeId, path: &[String]) -> Option<ScopeId> {
        let Scope { target, module, .. } = &self.names.scopes[from];
        let module = match path {
            [root] if root == "crate" => &[],
            [root, parents @ ..] if root == "self" || root == "super" => {
                let parents = if root == "super" { path } else { parents };
                if parents.iter().any(|name| name != "super") {
                    return None;
                }
                &module[..module.len().checked_sub(parents.len())?]
            }
            _ => return None,
        };
        self.names.modules.get(target)?.get(module).copied()
    }

    fn source(&self, name: Name) -> Option<Source> {
        match name {
            Name::Item(scope, path) => {
                let [module] = path.as_slice() else {
                    return None;
                };
                let scope = &self.names.scopes[scope];
                let child = [scope.module.as_slice(), std::slice::from_ref(module)].concat();
                let modules = self.names.modules.get(scope.target)?;
                modules.get(&child).copied().map(Source::Module)
            }
            Name::External(path) | Name::PossiblyExternal(path) => {
                if let [root] = path.as_slice() {
                    let targets = self.names.libraries.get(root.as_str());
                    if let Some([target]) = targets.map(Vec::as_slice) {
                        let root = self.names.modules.get(target)?.get([].as_slice())?;
                        return Some(Source::Module(*root));
                    }
                }
                Some(Source::External(path))
            }
        }
    }

    /// Actix has a macro and a function for each method, such as `actix_web::get` and
    /// `actix_web::web::get`, and one module can import both.
    fn is_in_namespace(&self, name: &Name) -> bool {
        match name.external() {
            Some(path) if path[0] == "actix_web" && self.namespace != Namespace::Type => {
                is_actix_macro(path) == (self.namespace == Namespace::Macro)
            }
            _ => true,
        }
    }

    fn in_crates(&mut self, from: ScopeId, path: &[String]) -> Found {
        let Some((first, rest)) = path.split_first() else {
            return Found::default();
        };
        if let Some([target]) = self.names.libraries.get(first.as_str()).map(Vec::as_slice) {
            let mut found = self.in_module(from, target, &[], rest);
            if !found.names.is_empty() {
                found.is_certain = true;
                return found;
            }
        }
        Found {
            names: vec![Name::PossiblyExternal(path.to_vec())],
            is_certain: false,
        }
    }
}

struct BlockItems<'a, 'n> {
    names: &'n mut Names<'a>,
    ids: &'n FunctionIds,
    file: &'a SourceFile,
    module: ScopeId,
}

impl<'a> Visit<'a> for BlockItems<'a, '_> {
    visit_production_code!('a);

    fn visit_item(&mut self, _: &'a Item) {}

    fn visit_block(&mut self, block: &'a Block) {
        let items: Vec<_> = block
            .stmts
            .iter()
            .filter_map(|statement| match statement {
                Stmt::Item(item) => Some(item),
                _ => None,
            })
            .collect();
        if !items.is_empty() {
            let Scope { target, module, .. } = &self.names.scopes[self.module];
            let (target, module) = (*target, module.clone());
            let start = block_start(block);
            let parent = self.names.scope_at(self.file, &module, start);
            let id = self.names.scopes.len();
            let scope = Scope::new(target, module, parent);
            self.names.scopes.push(scope);
            for item in items {
                self.names.add_item(id, self.file, item, self.ids);
            }
            let end = block.brace_token.span.close().end();
            let blocks = self.names.blocks.entry(file_id(self.file)).or_default();
            blocks.push((start..end, id));
        }
        syn::visit::visit_block(self, block);
    }
}

fn file_id(file: &SourceFile) -> FileId {
    std::ptr::from_ref(file)
}

fn block_start(block: &Block) -> LineColumn {
    block.brace_token.span.open().start()
}

fn is_private(visibility: &Visibility) -> bool {
    matches!(visibility, Visibility::Inherited)
}

pub(super) fn path_start(path: &Path) -> LineColumn {
    let first = path.segments.first();
    first.map_or(LineColumn { line: 1, column: 0 }, |segment| {
        segment.ident.span().start()
    })
}
