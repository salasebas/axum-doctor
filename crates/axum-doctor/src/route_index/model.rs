use camino::Utf8PathBuf;
use proc_macro2::LineColumn;
use std::collections::BTreeMap;
use std::rc::Rc;
use syn::spanned::Spanned;
use syn::{Block, Expr, ExprPath, Item, ItemFn, Stmt, Type};

use crate::model::{
    Confidence, HttpMethod, RouteInfo, RouterTopology, SourceFile, SourceSpan, SourceTarget,
    UnresolvedRouteReference, UnresolvedRouteReferenceKind, UseImport,
};
use crate::source_index::imports_of;

use super::paths::{path_segments, rooted_segments, rooted_target, ABSOLUTE};
use super::symbols::{Caller, FunctionSymbolIndex};

#[derive(Debug, Default)]
pub(super) struct ExtractedTopology {
    pub(super) routes: Vec<RouteInfo>,
    pub(super) routers: Vec<RouterTopology>,
    pub(super) unresolved_references: Vec<UnresolvedRouteReference>,
    pub(super) handler_keys: Vec<FunctionSymbolKey>,
}

impl ExtractedTopology {
    pub(super) fn extend(&mut self, other: Self) {
        self.routes.extend(other.routes);
        self.routers.extend(other.routers);
        self.unresolved_references
            .extend(other.unresolved_references);
        self.handler_keys.extend(other.handler_keys);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RouterSummary {
    pub(super) id: String,
    pub(super) package: String,
    pub(super) label: Option<String>,
    pub(super) span: SourceSpan,
    pub(super) operations: Vec<RouterOperation>,
    pub(super) initial_confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scope {
    target: SourceTarget,
    pub(super) module_path: Vec<String>,
    bindings: BTreeMap<String, LocalBinding>,
    pub(super) imports: Vec<Rc<[UseImport]>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalBinding {
    RouterImport,
    OtherImport,
    RouterAlias,
    LocalType,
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
        let bindings = function
            .sig
            .generics
            .type_params()
            .filter(|param| !file.test_code.contains(param.ident.span()))
            .map(|param| (param.ident.to_string(), LocalBinding::LocalType))
            .collect();
        let mut scope = Self {
            target: file.target.clone(),
            module_path,
            bindings,
            imports: Vec::new(),
        };
        scope.add_bindings(file, &function.block);
        scope
    }

    pub(super) fn add_bindings(&mut self, file: &SourceFile, block: &Block) {
        let mut imports = Vec::new();
        for statement in &block.stmts {
            let Stmt::Item(item) = statement else {
                continue;
            };
            if file.test_code.contains(item.span()) {
                continue;
            }
            let (ident, binding) = match item {
                Item::Use(item) => {
                    for mut import in imports_of(item, &self.module_path, false, file.span_at(1, 1))
                    {
                        import.target = rooted_target(&import);
                        let binding = if is_axum_router_path(&import.target) {
                            LocalBinding::RouterImport
                        } else {
                            LocalBinding::OtherImport
                        };
                        self.bindings.insert(import.alias.clone(), binding);
                        imports.push(import);
                    }
                    continue;
                }
                Item::Struct(item) => (&item.ident, LocalBinding::LocalType),
                Item::Enum(item) => (&item.ident, LocalBinding::LocalType),
                Item::Union(item) => (&item.ident, LocalBinding::LocalType),
                Item::Mod(item) => (&item.ident, LocalBinding::LocalType),
                Item::Type(item) => {
                    let binding = match item.ty.as_ref() {
                        Type::Path(ty)
                            if ty.qself.is_none()
                                && is_axum_router_path(&rooted_segments(&ty.path)) =>
                        {
                            LocalBinding::RouterAlias
                        }
                        _ => LocalBinding::LocalType,
                    };
                    (&item.ident, binding)
                }
                _ => continue,
            };
            self.bindings.insert(ident.to_string(), binding);
        }
        if !imports.is_empty() {
            self.imports.push(imports.into());
        }
    }

    pub(super) fn is_axum_router(
        &self,
        name: &str,
        file: &SourceFile,
        symbols: &FunctionSymbolIndex,
    ) -> bool {
        match self.bindings.get(name) {
            Some(LocalBinding::RouterImport | LocalBinding::RouterAlias) => true,
            Some(LocalBinding::LocalType) => false,
            Some(LocalBinding::OtherImport) => name == "Router",
            None => {
                name == "Router"
                    || symbols
                        .import_target(file, &self.module_path, name)
                        .is_some_and(is_axum_router_path)
            }
        }
    }

    pub(super) fn module_caller(&self) -> Caller<'_> {
        Caller {
            target: &self.target,
            module: &self.module_path,
            is_shadowed: false,
        }
    }

    pub(super) fn caller(&self, path: &[String]) -> Caller<'_> {
        Caller {
            is_shadowed: path
                .first()
                .and_then(|name| self.bindings.get(name))
                .is_some_and(|binding| {
                    matches!(
                        binding,
                        LocalBinding::RouterImport | LocalBinding::OtherImport
                    )
                }),
            ..self.module_caller()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RouterOperation {
    Route(Rc<RouteCall>),
    Service,
    Nest(NestCall),
    Merge(MergeCall),
    Fallback(FallbackCall),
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

    pub(super) fn in_file(&self, file: &SourceFile) -> bool {
        self.package == file.package && self.file == file.scanned_path && self.view == file.view
    }
}
