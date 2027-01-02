use syn::{Expr, FnArg, GenericArgument, Pat, PathArguments, Type};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::{Function, FunctionIndex};

use super::upload::{Source, Upload};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Policy(u8);

impl Default for Policy {
    fn default() -> Self {
        Self::INHERITED
    }
}

impl Policy {
    pub(super) const INHERITED: Self = Self(1);
    const MAX: Self = Self(2);
    const DISABLED: Self = Self(4);
    pub(super) const CAPPED: Self = Self(8);
    pub(super) const UNKNOWN: Self = Self::INHERITED
        .join(Self::MAX)
        .join(Self::DISABLED)
        .join(Self::CAPPED);

    pub(super) fn constructor(path: &[String]) -> Self {
        match path.join("::").as_str() {
            "axum::extract::DefaultBodyLimit::max" => Self::MAX,
            "axum::extract::DefaultBodyLimit::disable" => Self::DISABLED,
            "tower_http::limit::RequestBodyLimitLayer::new" => Self::CAPPED,
            _ if path.iter().any(|segment| segment.contains("BodyLimit")) => Self::UNKNOWN,
            _ => Self::INHERITED,
        }
    }

    pub(super) fn outside(self, inner: Self) -> Self {
        if self == Self::CAPPED {
            return Self::CAPPED;
        }
        let mut outcomes = Self(inner.0 & !Self::INHERITED.0);
        if inner.contains(Self::INHERITED) {
            outcomes = outcomes.join(self);
        }
        if self.contains(Self::CAPPED) {
            outcomes = outcomes.join(Self::CAPPED);
        }
        outcomes
    }

    pub(super) const fn join(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    fn contains(self, outcome: Self) -> bool {
        self.0 & outcome.0 != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Method {
    pub(super) name: String,
    upload: Option<Upload>,
    pub(super) policy: Policy,
}

impl Method {
    pub(super) fn handler(
        index: &FunctionIndex<'_>,
        caller: &Function<'_>,
        name: &str,
        expr: Option<&Expr>,
        policy: Policy,
    ) -> Self {
        let upload = match expr {
            Some(Expr::Closure(closure)) => match closure.inputs.last() {
                Some(Pat::Type(arg)) => upload(index, caller, &arg.ty, Source::Expr(&closure.body)),
                _ => None,
            },
            Some(Expr::Path(path)) => index
                .resolve(caller, &path.path)
                .map(|id| &index.functions[id])
                .and_then(|function| match function.signature.inputs.last()? {
                    FnArg::Typed(arg) => {
                        upload(index, function, &arg.ty, Source::Block(function.block))
                    }
                    FnArg::Receiver(_) => None,
                }),
            _ => None,
        };
        Self {
            name: name.to_ascii_uppercase(),
            upload,
            policy,
        }
    }

    pub(super) fn unresolved(policy: Policy) -> Self {
        Self {
            name: String::new(),
            upload: None,
            policy,
        }
    }

    pub(super) fn join(&mut self, other: Self) {
        self.policy = self.policy.join(other.policy);
        if self.upload != other.upload {
            self.upload = None;
        }
    }

    pub(in crate::rules) fn limit_above_default(&self) -> Option<u64> {
        self.upload
            .as_ref()
            .filter(|_| self.policy == Policy::INHERITED)?
            .own_limit
    }

    pub(in crate::rules) fn hidden_rejection(&self) -> Option<&SourceSpan> {
        self.upload
            .as_ref()
            .filter(|_| !self.policy.contains(Policy::DISABLED))?
            .hidden_rejection
            .as_ref()
    }
}

fn upload(
    index: &FunctionIndex<'_>,
    scope: &Function<'_>,
    ty: &Type,
    source: Source<'_>,
) -> Option<Upload> {
    extractor(index, scope, ty)
        .filter(|name| is_multipart(name))
        .map(|_| Upload::inspect(index, scope, source))
}

pub(super) fn is_multipart(name: &str) -> bool {
    matches!(
        name,
        "axum::extract::Multipart" | "axum::extract::multipart::Multipart"
    )
}

pub(super) fn extractor(
    index: &FunctionIndex<'_>,
    scope: &Function<'_>,
    ty: &Type,
) -> Option<String> {
    let Type::Path(ty) = ty else { return None };
    let name = index.canonical_path(scope, &ty.path).join("::");
    if !matches!(
        name.as_str(),
        "Option"
            | "Result"
            | "std::option::Option"
            | "std::result::Result"
            | "core::option::Option"
            | "core::result::Result"
    ) {
        return Some(name);
    }
    let PathArguments::AngleBracketed(args) = &ty.path.segments.last()?.arguments else {
        return None;
    };
    match args.args.first()? {
        GenericArgument::Type(inner) => extractor(index, scope, inner),
        _ => None,
    }
}
