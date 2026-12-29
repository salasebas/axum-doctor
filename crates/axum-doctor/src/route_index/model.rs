use camino::Utf8PathBuf;
use std::collections::BTreeSet;
use syn::{Expr, ExprPath, Item, ItemFn, Path, Stmt};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{
    Confidence, HttpMethod, RouteInfo, RouterTopology, SourceFile, SourceSpan,
    UnresolvedRouteReference, UnresolvedRouteReferenceKind, UseImport,
};
use crate::source_index::imports_of;

use super::paths::{path_segments, rooted_segments, rooted_target};
use super::symbols::Caller;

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
    module_path: Vec<String>,
    test_only: bool,
    imports: Vec<UseImport>,
}

impl Scope {
    pub(super) fn new(file: &SourceFile, module_path: Vec<String>, function: &ItemFn) -> Self {
        let test_only = is_test_only(&function.attrs);
        let imports = function
            .block
            .stmts
            .iter()
            .filter_map(|statement| match statement {
                Stmt::Item(Item::Use(item)) if test_only || !is_test_only(&item.attrs) => Some(
                    imports_of(item, &module_path, test_only, file.span_at(1, 1)),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        Self {
            module_path,
            test_only,
            imports,
        }
    }

    pub(super) fn caller<'a>(&'a self, package: &'a str) -> Caller<'a> {
        Caller {
            package,
            module: &self.module_path,
            test_only: self.test_only,
        }
    }

    pub(super) fn path(&self, path: &Path) -> Vec<String> {
        let segments = rooted_segments(path);
        let targets = self
            .imports
            .iter()
            .filter(|import| import.binds(&segments))
            .map(rooted_target)
            .collect::<BTreeSet<_>>();
        let mut targets = targets.into_iter();
        match (targets.next(), targets.next()) {
            (None, _) => segments,
            (Some(target), None) => [&target, &segments[1..]].concat(),
            (Some(_), Some(_)) => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RouterOperation {
    Route(RouteCall),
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
            segments: scope.path(&path.path),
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
    pub(crate) start_line: usize,
    pub(crate) name: String,
}
