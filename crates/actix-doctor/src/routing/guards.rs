use std::collections::BTreeSet;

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
    pub(crate) fn none() -> Self {
        Self {
            methods: MethodSet::Every,
            has_custom: false,
        }
    }

    pub(crate) fn method(method: &str) -> Self {
        Self::any_method([method])
    }

    pub(crate) fn any_method<'method>(methods: impl IntoIterator<Item = &'method str>) -> Self {
        Self {
            methods: MethodSet::Only(methods.into_iter().map(str::to_owned).collect()),
            has_custom: false,
        }
    }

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

    pub(crate) fn or(&self, other: &Self) -> Self {
        if self.has_custom || other.has_custom {
            return Self::custom();
        }
        Self {
            methods: self.methods.union(&other.methods),
            has_custom: false,
        }
    }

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
