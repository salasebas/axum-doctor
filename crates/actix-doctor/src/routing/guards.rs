use std::collections::BTreeSet;

/// The method of a request, as far as guards can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method<'name> {
    Named(&'name str),
    /// A method that no guard names, such as `PROPFIND`. Only a service for every method takes it.
    AnyOther,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MethodSet {
    Every,
    Only(BTreeSet<String>),
}

impl MethodSet {
    pub(crate) fn none() -> Self {
        Self::Only(BTreeSet::new())
    }

    pub(crate) fn contains(&self, method: Method<'_>) -> bool {
        match (self, method) {
            (Self::Every, _) => true,
            (Self::Only(methods), Method::Named(name)) => methods.contains(name),
            (Self::Only(_), Method::AnyOther) => false,
        }
    }

    pub(crate) fn intersection(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Every, methods) | (methods, Self::Every) => methods.clone(),
            (Self::Only(left), Self::Only(right)) => Self::Only(left & right),
        }
    }

    pub(crate) fn union(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Every, _) | (_, Self::Every) => Self::Every,
            (Self::Only(left), Self::Only(right)) => Self::Only(left | right),
        }
    }

    /// The methods to check one by one. A set that contains all of them contains this set.
    pub(crate) fn listed(&self) -> Vec<Method<'_>> {
        match self {
            Self::Every => vec![Method::AnyOther],
            Self::Only(methods) => methods.iter().map(|name| Method::Named(name)).collect(),
        }
    }
}

/// The guards of one node. Actix requires all of them to pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Guards {
    methods: MethodSet,
    has_custom: bool,
}

impl Guards {
    /// No guard, as in `web::route()`, `web::to(handler)` and `web::scope(path)`.
    pub(crate) fn none() -> Self {
        Self {
            methods: MethodSet::Every,
            has_custom: false,
        }
    }

    pub(crate) fn method(method: &str) -> Self {
        Self::any_method([method])
    }

    /// `guard::Any(guard::Get()).or(guard::Post())`, which `#[route]` uses for its methods.
    pub(crate) fn any_method<'method>(methods: impl IntoIterator<Item = &'method str>) -> Self {
        Self {
            methods: MethodSet::Only(methods.into_iter().map(str::to_owned).collect()),
            has_custom: false,
        }
    }

    /// A guard whose result is not known, such as `fn_guard` or `guard::Header`.
    pub(crate) fn custom() -> Self {
        Self {
            methods: MethodSet::Every,
            has_custom: true,
        }
    }

    pub(crate) fn and(&self, other: &Self) -> Self {
        Self {
            methods: self.methods.intersection(&other.methods),
            has_custom: self.has_custom || other.has_custom,
        }
    }

    /// `guard::Any(self).or(other)`.
    pub(crate) fn or(&self, other: &Self) -> Self {
        if self.has_custom || other.has_custom {
            return Self::custom();
        }
        Self {
            methods: self.methods.union(&other.methods),
            has_custom: false,
        }
    }

    /// One name for each method, `ANY` for every method, or `NONE` when no method passes.
    pub(crate) fn method_names(&self) -> Vec<&str> {
        match &self.methods {
            MethodSet::Every => vec!["ANY"],
            MethodSet::Only(methods) if methods.is_empty() => vec!["NONE"],
            MethodSet::Only(methods) => methods.iter().map(String::as_str).collect(),
        }
    }

    pub(crate) fn has_custom(&self) -> bool {
        self.has_custom
    }

    pub(crate) fn methods_that_may_pass(&self) -> &MethodSet {
        &self.methods
    }

    pub(crate) fn methods_that_always_pass(&self) -> MethodSet {
        if self.has_custom {
            MethodSet::none()
        } else {
            self.methods.clone()
        }
    }
}
