use std::rc::Rc;

use proc_macro2::LineColumn;
use web_doctor_core::{Confidence, SourceSpan};
use web_doctor_engine::model::HttpMethod;
use web_doctor_engine::resolution::{FunctionReference, Handlers};

use crate::routes::{
    BuildPanic, PathRegistration, RouteInfo, RouterTopology, UnresolvedRouteReference,
    UnresolvedRouteReferenceKind,
};

const MAX_NESTED_OPERATIONS: usize = 4_096;

#[derive(Debug, Default)]
pub(super) struct ExtractedTopology {
    pub(super) routes: Vec<RouteInfo>,
    pub(super) routers: Vec<RouterTopology>,
    pub(super) unresolved_references: Vec<UnresolvedRouteReference>,
    pub(super) handlers: Handlers,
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
    pub(super) handler: Option<FunctionReference>,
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
    pub(super) handler: Option<FunctionReference>,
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
