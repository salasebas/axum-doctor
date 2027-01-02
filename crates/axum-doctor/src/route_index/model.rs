use camino::Utf8PathBuf;
use proc_macro2::LineColumn;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use syn::visit::Visit;
use syn::{Block, Expr, ExprPath, Item, ItemFn, Stmt, Type};

use crate::model::{
    BuildPanic, Confidence, HttpMethod, PathRegistration, RouteInfo, RouterTopology, SourceFile,
    SourceSpan, SourceTarget, UnresolvedRouteReference, UnresolvedRouteReferenceKind, UseImport,
};
use crate::source_index::imports_of;

use super::paths::{path_segments, rooted_segments, rooted_target, ABSOLUTE};
use super::symbols::{Caller, FunctionSymbolIndex};

const MAX_NESTED_OPERATIONS: usize = 4_096;

#[derive(Debug, Default)]
pub(super) struct ExtractedTopology {
    pub(super) routes: Vec<RouteInfo>,
    pub(super) routers: Vec<RouterTopology>,
    pub(super) unresolved_references: Vec<UnresolvedRouteReference>,
    pub(super) handler_keys: BTreeSet<FunctionSymbolKey>,
    pub(super) registrations: Vec<Vec<PathRegistration>>,
    pub(super) build_panics: Vec<BuildPanic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct FileId(pub(super) usize);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RouterSummary {
    pub(super) id: String,
    pub(super) origin: String,
    pub(super) plain_clone_of: Option<CloneSource>,
    pub(super) file: FileId,
    pub(super) label: Option<String>,
    pub(super) span: SourceSpan,
    pub(super) operations: Vec<RouterCall>,
    pub(super) initial_confidence: Confidence,
}

impl RouterSummary {
    /// Rejects routers that hold so many copies of each other that every level doubles them.
    pub(super) fn can_be_nested(&self) -> bool {
        self.total_operations() <= MAX_NESTED_OPERATIONS
    }

    fn total_operations(&self) -> usize {
        let nested = self.operations.iter().map(|call| {
            let router = match &call.operation {
                RouterOperation::Nest(nest) => &nest.router,
                RouterOperation::Merge(merge) => &merge.router,
                _ => return 1,
            };
            1 + router
                .summary
                .as_ref()
                .map_or(0, |child| child.total_operations())
        });
        nested.sum()
    }

    pub(super) fn conditional_if(mut self, is_conditional: bool) -> Self {
        for call in &mut self.operations {
            call.conditional |= is_conditional;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CloneSource {
    pub(super) block: usize,
    pub(super) binding: String,
    pub(super) cloned_at: LineColumn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scope {
    target: SourceTarget,
    pub(super) module_path: Vec<String>,
    pub(super) blocks: Vec<Rc<BlockScope>>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct BlockScope {
    pub(super) imports: Vec<UseImport>,
    pub(super) types: BTreeMap<String, LocalType>,
    pub(super) values: BTreeSet<String>,
    pub(super) variables: BTreeMap<String, Option<Rc<HandlerReference>>>,
}

impl BlockScope {
    pub(super) fn binds_value(&self, name: &str) -> bool {
        self.variables.contains_key(name) || self.values.contains(name)
    }
}

impl<'ast> Visit<'ast> for BlockScope {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.variables.insert(pat.ident.to_string(), None);
        syn::visit::visit_pat_ident(self, pat);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LocalType {
    Module,
    RouterAlias,
    Other,
}

fn is_axum_router_path(path: &[String]) -> bool {
    let path = match path {
        [root, rest @ ..] if root == ABSOLUTE => rest,
        _ => path,
    };
    path == ["axum", "Router"] || path == ["axum", "routing", "Router"]
}

impl Scope {
    pub(super) fn new(file: &SourceFile, module_path: Vec<String>, function: &ItemFn) -> Self {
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
        scope.add_bindings(file, &function.block);
        scope
    }

    pub(super) fn add_bindings(&mut self, file: &SourceFile, block: &Block) {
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
                        Type::Path(ty)
                            if ty.qself.is_none()
                                && is_axum_router_path(&rooted_segments(&ty.path)) =>
                        {
                            LocalType::RouterAlias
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

    pub(super) fn bind_pattern(&mut self, pat: &syn::Pat) {
        if let Some(block) = self.blocks.last_mut() {
            Rc::make_mut(block).visit_pat(pat);
        }
    }

    pub(super) fn bind_alias(&mut self, name: String, target: HandlerReference) {
        if let Some(block) = self.blocks.last_mut() {
            Rc::make_mut(block)
                .variables
                .insert(name, Some(Rc::new(target)));
        }
    }

    fn alias(&self, name: &str) -> Option<&HandlerReference> {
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

    pub(super) fn is_axum_router(
        &self,
        name: &str,
        file: &SourceFile,
        symbols: &FunctionSymbolIndex,
    ) -> bool {
        for block in self.blocks.iter().rev() {
            if let Some(ty) = block.types.get(name) {
                return *ty == LocalType::RouterAlias;
            }
            if let Some(import) = block
                .imports
                .iter()
                .rev()
                .find(|import| import.alias == name)
            {
                return name == "Router" || is_axum_router_path(&import.target);
            }
        }
        name == "Router"
            || symbols
                .import_target(file, &self.module_path, name)
                .is_some_and(is_axum_router_path)
    }

    pub(super) fn caller(&self) -> Caller<'_> {
        Caller {
            target: &self.target,
            module: &self.module_path,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RouterCall {
    pub(super) file: FileId,
    pub(super) conditional: bool,
    pub(super) operation: RouterOperation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RouterOperation {
    Route(Rc<RouteCall>),
    Service(ServiceCall),
    Nest(NestCall),
    Merge(MergeCall),
    Fallback(FallbackCall),
    FallbackService,
    ResetFallback,
    RouteLayer(LayerCall),
    RouterLayer(LayerCall),
    State(StateCall),
    Unresolved(UnresolvedCall),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RouteCall {
    pub(super) path: String,
    pub(super) methods: Vec<MethodRouterCall>,
    pub(super) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ServiceCall {
    pub(super) path: Option<String>,
    pub(super) is_nested: bool,
    pub(super) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NestCall {
    pub(super) prefix: String,
    pub(super) router: RouterReference,
    pub(super) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MergeCall {
    pub(super) router: RouterReference,
    pub(super) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FallbackCall {
    pub(super) handler: Option<HandlerReference>,
    pub(super) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LayerCall {
    pub(super) layer: String,
    pub(super) auth_markers: Vec<String>,
    pub(super) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StateCall {
    pub(super) state: String,
    pub(super) span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UnresolvedCall {
    pub(super) kind: UnresolvedRouteReferenceKind,
    pub(super) reference: String,
    pub(super) span: SourceSpan,
    pub(super) known_registrations: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RouterReference {
    pub(super) summary: Option<Box<RouterSummary>>,
    pub(super) reference: String,
    pub(super) span: SourceSpan,
    pub(super) confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MaterializedRoute {
    pub(super) id: String,
    pub(super) file: FileId,
    pub(super) info: RouteInfo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MethodRouterCall {
    pub(super) method: HttpMethod,
    pub(super) handler: Option<HandlerReference>,
    pub(super) auth_markers: Vec<String>,
}

impl MethodRouterCall {
    pub(super) fn handler_path(&self) -> &str {
        self.handler
            .as_ref()
            .map(|handler| handler.source_path.as_str())
            .unwrap_or("")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HandlerReference {
    pub(super) display_name: String,
    pub(super) source_path: String,
    pub(super) segments: Vec<String>,
    pub(super) scope: Scope,
}

impl HandlerReference {
    pub(super) fn from_expr(expr: &Expr, scope: &Scope) -> Option<Self> {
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

    pub(super) fn is_bare(&self) -> bool {
        !self.source_path.contains("::")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FunctionSymbolKey {
    pub(crate) package: String,
    pub(crate) file: Utf8PathBuf,
    pub(crate) view: usize,
    pub(crate) start: LineColumn,
}

impl FunctionSymbolKey {
    pub(crate) fn new(file: &SourceFile, start: LineColumn) -> Self {
        Self {
            package: file.package.clone(),
            file: file.scanned_path.clone(),
            view: file.view,
            start,
        }
    }
}
