use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use camino::Utf8PathBuf;
use proc_macro2::LineColumn;
use syn::visit::Visit;
use syn::{Block, Expr, ExprPath, Item, ItemFn, Stmt, Type};

use crate::model::{FunctionInfo, SourceFile, SourceTarget, UseImport};
use crate::source_index::imports_of;

use super::paths::{path_segments, rooted_segments, rooted_target};
use super::symbols::{Caller, FunctionSymbolIndex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    target: SourceTarget,
    pub module_path: Vec<String>,
    pub(super) blocks: Vec<Rc<BlockScope>>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct BlockScope {
    pub(super) imports: Vec<UseImport>,
    pub(super) types: BTreeMap<String, LocalType>,
    pub(super) values: BTreeSet<String>,
    pub(super) variables: BTreeMap<String, Option<Rc<FunctionReference>>>,
}

impl BlockScope {
    fn binds_value(&self, name: &str) -> bool {
        self.variables.contains_key(name) || self.values.contains(name)
    }
}

impl<'ast> Visit<'ast> for BlockScope {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.variables.insert(pat.ident.to_string(), None);
        syn::visit::visit_pat_ident(self, pat);
    }
}

/// The variables that `pat` binds.
pub fn pattern_names(pat: &syn::Pat) -> BTreeSet<String> {
    let mut names = BlockScope::default();
    names.visit_pat(pat);
    names.variables.into_keys().collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LocalType {
    Module,
    Alias(Vec<String>),
    Other,
}

/// The meaning of a type name. Paths keep the spelling of the alias or import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeName<'a> {
    Alias(&'a [String]),
    Imported(&'a [String]),
    /// A type parameter, or an item that a block declares.
    Declared,
    Unknown,
}

impl Scope {
    pub fn new(file: &SourceFile, module_path: Vec<String>, function: &ItemFn) -> Self {
        let types = function
            .sig
            .generics
            .type_params()
            .filter(|param| !file.test_code.contains(param.ident.span()))
            .map(|param| (param.ident.to_string(), LocalType::Other))
            .collect();
        let mut params = BlockScope {
            types,
            ..BlockScope::default()
        };
        for input in &function.sig.inputs {
            if let syn::FnArg::Typed(arg) = input {
                if !file.test_code.contains_node(arg) {
                    params.visit_pat(&arg.pat);
                }
            }
        }
        let mut scope = Self {
            target: file.target.clone(),
            module_path,
            blocks: Vec::new(),
        };
        if !params.types.is_empty() || !params.variables.is_empty() {
            scope.blocks.push(Rc::new(params));
        }
        scope.enter_block(file, &function.block);
        scope
    }

    /// Enters a scope without names, such as a closure or a match arm.
    pub fn enter(&mut self) {
        self.blocks.push(Rc::default());
    }

    /// Enters `block` with the items it declares.
    pub fn enter_block(&mut self, file: &SourceFile, block: &Block) {
        let mut names = BlockScope::default();
        for statement in &block.stmts {
            let Stmt::Item(item) = statement else {
                continue;
            };
            if file.test_code.contains_node(item) {
                continue;
            }
            let (ident, binding) = match item {
                Item::Use(item) => {
                    for mut import in imports_of(item, &self.module_path, false, file.span_at(1, 1))
                    {
                        import.target = rooted_target(&import);
                        names.imports.push(import);
                    }
                    continue;
                }
                Item::Fn(item) => {
                    names.values.insert(item.sig.ident.to_string());
                    continue;
                }
                Item::Const(item) => {
                    names.values.insert(item.ident.to_string());
                    continue;
                }
                Item::Static(item) => {
                    names.values.insert(item.ident.to_string());
                    continue;
                }
                Item::Trait(item) => (&item.ident, LocalType::Other),
                Item::Struct(item) => {
                    if !matches!(item.fields, syn::Fields::Named(_)) {
                        names.values.insert(item.ident.to_string());
                    }
                    (&item.ident, LocalType::Other)
                }
                Item::Enum(item) => (&item.ident, LocalType::Other),
                Item::Union(item) => (&item.ident, LocalType::Other),
                Item::Mod(item) => (&item.ident, LocalType::Module),
                Item::Type(item) => {
                    let binding = match item.ty.as_ref() {
                        Type::Path(ty) if ty.qself.is_none() => {
                            LocalType::Alias(rooted_segments(&ty.path))
                        }
                        _ => LocalType::Other,
                    };
                    (&item.ident, binding)
                }
                _ => continue,
            };
            names.types.insert(ident.to_string(), binding);
        }
        self.blocks.push(Rc::new(names));
    }

    pub fn leave(&mut self) {
        self.blocks.pop();
    }

    /// The number of scopes entered, which [`binds_value_from`](Self::binds_value_from) takes.
    pub fn depth(&self) -> usize {
        self.blocks.len()
    }

    /// Reports whether a scope at `depth` or deeper binds `name` to a value.
    pub fn binds_value_from(&self, depth: usize, name: &str) -> bool {
        self.blocks[depth..]
            .iter()
            .any(|block| block.binds_value(name))
    }

    pub fn bind_pattern(&mut self, pat: &syn::Pat) {
        if let Some(block) = self.blocks.last_mut() {
            Rc::make_mut(block).visit_pat(pat);
        }
    }

    pub fn bind_alias(&mut self, name: String, target: FunctionReference) {
        if let Some(block) = self.blocks.last_mut() {
            Rc::make_mut(block)
                .variables
                .insert(name, Some(Rc::new(target)));
        }
    }

    fn alias(&self, name: &str) -> Option<&FunctionReference> {
        for block in self.blocks.iter().rev() {
            if let Some(variable) = block.variables.get(name) {
                return variable.as_deref();
            }
            let may_import = |import: &UseImport| import.is_glob || import.alias == name;
            if block.values.contains(name) || block.imports.iter().any(may_import) {
                return None;
            }
        }
        None
    }

    /// What `name` stands for when it is used as a type in this scope.
    pub fn type_name<'a>(
        &'a self,
        name: &str,
        file: &SourceFile,
        symbols: &'a FunctionSymbolIndex,
    ) -> TypeName<'a> {
        for block in self.blocks.iter().rev() {
            if let Some(ty) = block.types.get(name) {
                return match ty {
                    LocalType::Alias(target) => TypeName::Alias(target),
                    LocalType::Module | LocalType::Other => TypeName::Declared,
                };
            }
            if let Some(import) = block
                .imports
                .iter()
                .rev()
                .find(|import| import.alias == name)
            {
                return TypeName::Imported(&import.target);
            }
        }
        symbols
            .import_target(file, &self.module_path, name)
            .map_or(TypeName::Unknown, TypeName::Imported)
    }

    pub(super) fn caller(&self) -> Caller<'_> {
        Caller {
            target: &self.target,
            module: &self.module_path,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionReference {
    pub(crate) display_name: String,
    pub source_path: String,
    pub segments: Vec<String>,
    pub scope: Scope,
}

impl FunctionReference {
    pub fn from_expr(expr: &Expr, scope: &Scope) -> Option<Self> {
        match expr {
            Expr::Group(group) => Self::from_expr(&group.expr, scope),
            Expr::Paren(paren) => Self::from_expr(&paren.expr, scope),
            Expr::Reference(reference) => Self::from_expr(&reference.expr, scope),
            Expr::Path(path) => Self::from_expr_path(path, scope),
            _ => None,
        }
    }

    fn from_expr_path(path: &ExprPath, scope: &Scope) -> Option<Self> {
        if path.qself.is_some() {
            return None;
        }
        let segments = path_segments(&path.path)?;
        let display_name = segments.last()?.clone();
        if let ([name], None) = (segments.as_slice(), path.path.leading_colon) {
            if let Some(target) = scope.alias(name) {
                return Some(target.clone());
            }
        }
        Some(Self {
            display_name,
            source_path: segments.join("::"),
            segments: rooted_segments(&path.path),
            scope: scope.clone(),
        })
    }

    pub(crate) fn is_bare(&self) -> bool {
        !self.source_path.contains("::")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FunctionSymbolKey {
    pub package: String,
    pub file: Utf8PathBuf,
    pub view: usize,
    pub start: LineColumn,
}

impl FunctionSymbolKey {
    pub fn new(file: &SourceFile, start: LineColumn) -> Self {
        Self {
            package: file.package.clone(),
            file: file.scanned_path.clone(),
            view: file.view,
            start,
        }
    }
}

/// The functions that a framework calls with a request.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Handlers(BTreeSet<FunctionSymbolKey>);

impl Handlers {
    pub fn keys(&self) -> impl Iterator<Item = &FunctionSymbolKey> {
        self.0.iter()
    }

    pub fn in_file<'a>(&self, file: &'a SourceFile) -> impl Iterator<Item = &'a FunctionInfo> {
        let first = FunctionSymbolKey::new(file, LineColumn { line: 0, column: 0 });
        let starts = self
            .0
            .range(&first..)
            .take_while(|key| {
                (&key.package, &key.file, key.view) == (&first.package, &first.file, first.view)
            })
            .map(|key| key.start)
            .collect::<BTreeSet<_>>();
        file.production_functions()
            .filter(move |function| starts.contains(&function.range.start))
    }
}

impl FromIterator<FunctionSymbolKey> for Handlers {
    fn from_iter<I: IntoIterator<Item = FunctionSymbolKey>>(keys: I) -> Self {
        Self(keys.into_iter().collect())
    }
}
