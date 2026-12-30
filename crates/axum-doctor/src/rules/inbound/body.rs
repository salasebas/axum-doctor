use syn::{Expr, FnArg, GenericArgument, Pat, PathArguments, Type};

use super::functions::{Function, FunctionIndex};
use super::known_calls::describe;
use super::value::Coverage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Policy(u8);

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
enum Input {
    Parts,
    Limited,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) struct Method {
    pub(in crate::rules) name: String,
    input: Input,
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
        let input = match expr {
            Some(Expr::Closure(closure)) => match closure.inputs.last() {
                None => Input::Parts,
                Some(Pat::Type(arg)) => extractor(index, caller, name, &arg.ty),
                Some(_) => Input::Unknown("untyped closure input".into()),
            },
            Some(Expr::Path(path)) => match index.resolve(caller, &path.path) {
                Some(id) => {
                    let function = &index.functions[id];
                    match function.signature.inputs.last() {
                        None => Input::Parts,
                        Some(FnArg::Typed(arg)) => extractor(index, function, name, &arg.ty),
                        Some(FnArg::Receiver(_)) => Input::Unknown("method receiver".into()),
                    }
                }
                None => unresolved_handler(expr),
            },
            _ => unresolved_handler(expr),
        };
        Self {
            name: name.to_ascii_uppercase(),
            input,
            policy,
        }
    }

    pub(super) fn unresolved(reason: &str, policy: Policy) -> Self {
        Self {
            name: String::new(),
            input: Input::Unknown(reason.to_owned()),
            policy,
        }
    }

    pub(super) fn join(&mut self, other: Self) {
        self.policy = self.policy.join(other.policy);
        if self.input != other.input {
            self.input = Input::Unknown("different handlers across branches".into());
        }
    }

    pub(in crate::rules) fn coverage(&self, axum: Option<&semver::Version>) -> Coverage {
        match (&self.input, self.policy) {
            (Input::Parts, _) | (_, Policy::CAPPED) => Coverage::Covered,
            (Input::Unknown(reason), _) => Coverage::Unresolved(reason.clone()),
            (Input::Limited, Policy::DISABLED) => Coverage::Missing,
            (Input::Limited, policy) if policy.contains(Policy::DISABLED) => {
                Coverage::Unresolved("body limit depends on an unresolved policy or branch".into())
            }
            (Input::Limited, policy)
                if policy.contains(Policy::INHERITED)
                    && !axum.is_some_and(|version| {
                        version.major == 0 && matches!(version.minor, 7 | 8)
                    }) =>
            {
                Coverage::Unresolved("unconfirmed Axum version".into())
            }
            (Input::Limited, _) => Coverage::Covered,
        }
    }
}

fn unresolved_handler(expr: Option<&Expr>) -> Input {
    match expr.and_then(describe) {
        Some(name) => Input::Unknown(format!("unresolved handler `{name}`")),
        None => Input::Unknown("unresolved handler".into()),
    }
}

fn extractor(index: &FunctionIndex<'_>, scope: &Function<'_>, method: &str, ty: &Type) -> Input {
    let Type::Path(ty) = ty else {
        return Input::Unknown("unresolved extractor type".into());
    };
    let path = index.canonical_path(scope, &ty.path);
    let name = path.join("::");
    match name.as_str() {
        "Option"
        | "Result"
        | "std::option::Option"
        | "std::result::Result"
        | "core::option::Option"
        | "core::result::Result" => {
            if let Some(PathArguments::AngleBracketed(args)) =
                ty.path.segments.last().map(|s| &s.arguments)
            {
                if let Some(GenericArgument::Type(inner)) = args.args.first() {
                    return extractor(index, scope, method, inner);
                }
            }
        }
        "axum::Form" | "axum::extract::Form" | "axum::extract::RawForm" => {
            return if method == "get" {
                Input::Parts
            } else {
                Input::Limited
            };
        }
        "axum::Json"
        | "axum::extract::Json"
        | "axum::extract::Multipart"
        | "axum::extract::multipart::Multipart"
        | "axum::body::Bytes"
        | "bytes::Bytes"
        | "bytes::BytesMut"
        | "String"
        | "std::string::String"
        | "alloc::string::String" => {
            return Input::Limited;
        }
        "axum::body::Body" | "axum::extract::Request" | "axum::http::Request" | "http::Request" => {
            return Input::Unknown(format!("raw `{name}` may be limited manually"));
        }
        "axum::Extension"
        | "axum::extract::Extension"
        | "axum::extract::Path"
        | "axum::extract::Query"
        | "axum::extract::State"
        | "axum::extract::MatchedPath"
        | "axum::extract::OriginalUri"
        | "axum::extract::ConnectInfo"
        | "axum::extract::RawQuery"
        | "axum::extract::RawPathParams"
        | "axum::extract::NestedPath"
        | "axum::extract::WebSocketUpgrade"
        | "axum::extract::ws::WebSocketUpgrade" => return Input::Parts,
        _ => {}
    }
    let http = name.strip_prefix("axum::").unwrap_or(&name);
    if matches!(
        http,
        "http::HeaderMap"
            | "http::Method"
            | "http::Uri"
            | "http::Version"
            | "http::Extensions"
            | "http::request::Parts"
    ) || index.is_parts_extractor(scope, &path)
    {
        return Input::Parts;
    }
    Input::Unknown(format!("unresolved extractor `{name}`"))
}
