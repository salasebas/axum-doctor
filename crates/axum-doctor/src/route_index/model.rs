use camino::Utf8PathBuf;
use syn::{Expr, ExprPath};

use crate::model::{
    Confidence, HttpMethod, RouteInfo, RouterTopology, SourceSpan, UnresolvedRouteReference,
    UnresolvedRouteReferenceKind,
};

use super::paths::path_segments;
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
    pub(super) module_path: Vec<String>,
    pub(super) test_only: bool,
    pub(super) label: Option<String>,
    pub(super) span: SourceSpan,
    pub(super) operations: Vec<RouterOperation>,
    pub(super) initial_confidence: Confidence,
}

impl RouterSummary {
    pub(super) fn caller(&self) -> Caller<'_> {
        Caller {
            package: &self.package,
            module: &self.module_path,
            test_only: self.test_only,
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
}

impl HandlerReference {
    pub(super) fn from_expr(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::Group(group) => Self::from_expr(&group.expr),
            Expr::Paren(paren) => Self::from_expr(&paren.expr),
            Expr::Reference(reference) => Self::from_expr(&reference.expr),
            Expr::Path(path) => Self::from_expr_path(path),
            _ => None,
        }
    }

    fn from_expr_path(path: &ExprPath) -> Option<Self> {
        if path.qself.is_some() {
            return None;
        }
        let segments = path_segments(&path.path)?;
        let display_name = segments.last()?.clone();
        Some(Self {
            display_name,
            source_path: segments.join("::"),
            segments,
        })
    }

    pub(super) fn is_bare(&self) -> bool {
        self.segments.len() == 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FunctionSymbolKey {
    pub(crate) package: String,
    pub(crate) file: Utf8PathBuf,
    pub(crate) start_line: usize,
    pub(crate) name: String,
}
