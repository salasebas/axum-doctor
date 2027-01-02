use syn::Expr;
use web_doctor_core::SourceSpan;
use web_doctor_engine::resolution::last_segment;

/// Stands for the status of a deadline when the source does not show it.
pub(super) const TIMEOUT: &str = "timeout";
const MAX_PLACEMENTS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Rejection {
    pub(in crate::rules) layer: String,
    pub(in crate::rules) status: &'static str,
    pub(in crate::rules) span: SourceSpan,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum Cors {
    #[default]
    Absent,
    Unconfirmed,
    Layer(SourceSpan),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Order {
    cors: Cors,
    outside_cors: Vec<Rejection>,
    normalizes_path: bool,
}

impl Order {
    pub(super) fn constructor(
        path: &[String],
        first_arg: Option<&Expr>,
        span: impl FnOnce() -> SourceSpan,
    ) -> Self {
        let Some(name) = path
            .iter()
            .rev()
            .find(|segment| segment.starts_with(|first: char| first.is_ascii_uppercase()))
        else {
            return Self::default();
        };
        let from = |krate: &str| path[0] == *name || path[0] == krate;
        let status = match name.as_str() {
            "CorsLayer" if from("tower_http") => {
                return Self {
                    cors: Cors::Layer(span()),
                    ..Self::default()
                }
            }
            "NormalizePathLayer" if from("tower_http") => {
                return Self {
                    normalizes_path: true,
                    ..Self::default()
                }
            }
            _ if may_set_cors(name) => return Self::unconfirmed_cors(),
            "TimeoutLayer" if path.ends_with(&["with_status_code".to_owned()]) => {
                first_arg.map_or(TIMEOUT, timeout_status)
            }
            "TimeoutLayer" if path[0] == "tower_http" => "408",
            "TimeoutLayer" if from("tower") => TIMEOUT,
            "GovernorLayer" if from("tower_governor") => "429",
            "RequestBodyLimitLayer" if from("tower_http") => "413",
            "RequireAuthorizationLayer" | "AsyncRequireAuthorizationLayer"
                if from("tower_http") =>
            {
                "401"
            }
            "ValidateRequestHeaderLayer"
                if from("tower_http")
                    && path
                        .last()
                        .is_some_and(|method| method == "bearer" || method == "basic") =>
            {
                "401"
            }
            _ => return Self::default(),
        };
        Self::rejecting(name.clone(), status, span())
    }

    pub(super) fn rejecting(layer: String, status: &'static str, span: SourceSpan) -> Self {
        Self {
            outside_cors: vec![Rejection {
                layer,
                status,
                span,
            }],
            ..Self::default()
        }
    }

    pub(super) fn unconfirmed_cors() -> Self {
        Self {
            cors: Cors::Unconfirmed,
            ..Self::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn normalizes_path(&self) -> bool {
        self.normalizes_path
    }

    pub(super) fn applied_at(mut self, span: &SourceSpan) -> Self {
        if let Cors::Layer(cors) = &mut self.cors {
            cors.clone_from(span);
        }
        for rejection in &mut self.outside_cors {
            rejection.span.clone_from(span);
        }
        self
    }

    pub(super) fn on_one_route(mut self) -> Self {
        if let Cors::Layer(_) = self.cors {
            self.cors = Cors::Unconfirmed;
        }
        self
    }

    pub(super) fn outside(mut self, inner: Self) -> Self {
        self.normalizes_path |= inner.normalizes_path;
        if self.cors == Cors::Absent {
            self.cors = inner.cors;
            self.add_rejections(inner.outside_cors);
        }
        self
    }

    pub(super) fn join(mut self, other: Self) -> Self {
        let normalizes_path = self.normalizes_path || other.normalizes_path;
        if matches!(other.cors, Cors::Layer(_)) && !matches!(self.cors, Cors::Layer(_)) {
            self = other;
        } else if matches!(self.cors, Cors::Layer(_)) == matches!(other.cors, Cors::Layer(_)) {
            if self.cors == Cors::Absent {
                self.cors = other.cors;
            }
            self.add_rejections(other.outside_cors);
        }
        self.normalizes_path = normalizes_path;
        self
    }

    fn without_cors_headers(&self) -> Option<(&SourceSpan, &[Rejection])> {
        match &self.cors {
            Cors::Layer(cors) if !self.outside_cors.is_empty() => Some((cors, &self.outside_cors)),
            _ => None,
        }
    }

    fn add_rejections(&mut self, rejections: Vec<Rejection>) {
        for rejection in rejections {
            if !self.outside_cors.contains(&rejection) {
                self.outside_cors.push(rejection);
            }
        }
    }
}

fn timeout_status(status: &Expr) -> &'static str {
    let Expr::Path(status) = status else {
        return TIMEOUT;
    };
    match last_segment(&status.path).as_str() {
        "REQUEST_TIMEOUT" => "408",
        "INTERNAL_SERVER_ERROR" => "500",
        "BAD_GATEWAY" => "502",
        "SERVICE_UNAVAILABLE" => "503",
        "GATEWAY_TIMEOUT" => "504",
        _ => TIMEOUT,
    }
}

pub(super) fn may_set_cors(name: &str) -> bool {
    name.to_ascii_lowercase().contains("cors")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MethodFallback {
    Default,
    Custom,
    Missed(SourceSpan),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Placement {
    order: Order,
    late_normalizer: Option<SourceSpan>,
    method_fallback: MethodFallback,
}

impl Placement {
    pub(super) const fn new(order: Order, method_fallback: MethodFallback) -> Self {
        Self {
            order,
            late_normalizer: None,
            method_fallback,
        }
    }

    pub(in crate::rules) fn rejections_outside_cors(&self) -> Option<(&SourceSpan, &[Rejection])> {
        self.order.without_cors_headers()
    }

    pub(in crate::rules) fn late_normalizer(&self) -> Option<&SourceSpan> {
        self.late_normalizer.as_ref()
    }

    pub(in crate::rules) fn missed_method_fallback(&self) -> Option<&SourceSpan> {
        match &self.method_fallback {
            MethodFallback::Missed(span) => Some(span),
            MethodFallback::Default | MethodFallback::Custom => None,
        }
    }

    pub(super) fn has_method_fallback(&self) -> bool {
        self.method_fallback == MethodFallback::Custom
    }

    pub(super) fn wrap(&mut self, layer: &Order) {
        if !layer.is_empty() {
            let inner = std::mem::take(&mut self.order);
            self.order = layer.clone().outside(inner);
        }
    }

    pub(super) fn normalize_late(&mut self, span: &SourceSpan) {
        self.late_normalizer.get_or_insert_with(|| span.clone());
    }

    pub(super) fn set_method_fallback(&mut self) {
        self.method_fallback = MethodFallback::Custom;
    }

    pub(super) fn add_after_method_fallback(&mut self, span: &SourceSpan) {
        if self.method_fallback == MethodFallback::Default {
            self.method_fallback = MethodFallback::Missed(span.clone());
        }
    }

    fn join(&mut self, other: Self) {
        self.order = std::mem::take(&mut self.order).join(other.order);
        if self.late_normalizer.is_none() {
            self.late_normalizer = other.late_normalizer;
        }
        if self.method_fallback == MethodFallback::Default
            || matches!(other.method_fallback, MethodFallback::Missed(_))
        {
            self.method_fallback = other.method_fallback;
        }
    }
}

pub(super) fn join_branch_placements(placements: &mut Vec<Placement>, other: Vec<Placement>) {
    if placements.len() == other.len() {
        for (placement, other) in placements.iter_mut().zip(other) {
            placement.join(other);
        }
    } else {
        add_placements(placements, other);
    }
}

pub(super) fn add_placements(placements: &mut Vec<Placement>, other: Vec<Placement>) {
    for placement in other {
        if placements.len() < MAX_PLACEMENTS && !placements.contains(&placement) {
            placements.push(placement);
        }
    }
}
