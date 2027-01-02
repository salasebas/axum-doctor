//! Reads the method attributes of Actix, and the prefix that `#[scope]` puts before them.

use proc_macro2::Span;
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned;
use syn::{Attribute, Expr, ExprLit, Item, Lit, LitStr, MetaNameValue, Token};
use web_doctor_core::rust_rules::{is_conditional, is_test_only};
use web_doctor_engine::functions::Function;
use web_doctor_engine::model::SourceFile;
use web_doctor_engine::resolution::last_segment;

use crate::routing::guards::Guards;

use super::calls::method_named;
use super::names::Place;
use super::sources::{ActixPaths, Sources};

/// `#[get("/path")]` or `#[route("/path", method = "GET")]` on a function.
pub(super) struct MethodAttribute {
    pub(super) span: Span,
    pub(super) path: LitStr,
    /// The text that `#[scope]` puts before the path.
    pub(super) prefix: String,
    pub(super) guards: Guards,
    pub(super) is_conditional: bool,
    pub(super) app_data: Vec<Expr>,
    pub(super) layers: Vec<Expr>,
}

struct Arguments {
    path: LitStr,
    options: Vec<MetaNameValue>,
}

impl Parse for Arguments {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let path = input.parse()?;
        let mut options = Vec::new();
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if !input.is_empty() {
                options.push(input.parse()?);
            }
        }
        Ok(Self { path, options })
    }
}

/// The resources that naming this function in `service` registers, in order.
pub(super) fn method_attributes(
    paths: &ActixPaths<'_>,
    function: &Function<'_>,
    prefix: Option<&str>,
) -> Vec<MethodAttribute> {
    let mut found = Vec::new();
    let is_actix = |attribute: &Attribute, expected: &str| {
        let accept = |path: &[&str]| (*path == ["actix_web", expected]).then_some(());
        paths.external(function, attribute.path(), accept).is_some()
    };
    let has_routes = function.attributes.iter().any(|attribute| {
        last_segment(attribute.path()) == "routes" && is_actix(attribute, "routes")
    });
    for attribute in function.attributes {
        let in_routes = attribute
            .path()
            .get_ident()
            .map(ToString::to_string)
            .filter(|name| has_routes && is_method(name));
        let name = in_routes.or_else(|| {
            paths.external(function, attribute.path(), |path| {
                let ["actix_web", name] = path else {
                    return None;
                };
                is_method(name).then(|| (*name).to_owned())
            })
        });
        let Some(name) = name else {
            continue;
        };
        let Ok(arguments) = attribute.parse_args::<Arguments>() else {
            continue;
        };
        let is_prefixed = attribute.path().get_ident().is_some();
        let mut route = MethodAttribute {
            span: attribute.span(),
            path: arguments.path,
            prefix: prefix
                .filter(|_| is_prefixed)
                .unwrap_or_default()
                .to_owned(),
            guards: Guards::none(),
            is_conditional: is_conditional(function.attributes),
            app_data: Vec::new(),
            layers: Vec::new(),
        };
        let mut methods = Vec::new();
        methods.extend(method_named(&name).map(str::to_owned));
        for option in arguments.options {
            route.read(option, &mut methods);
        }
        let methods = Guards::any_method(methods.iter().map(String::as_str));
        route.guards = route.guards.and(&methods);
        found.push(route);
    }
    found
}

fn is_method(name: &str) -> bool {
    name == "route" || method_named(name).is_some()
}

impl MethodAttribute {
    fn read(&mut self, option: MetaNameValue, methods: &mut Vec<String>) {
        if option.path.is_ident("method") {
            methods.extend(string(&option.value).map(LitStr::value));
        } else if option.path.is_ident("guard") || option.path.is_ident("guard_obj") {
            self.guards = self.guards.and(&Guards::custom());
        } else if option.path.is_ident("app_data") {
            self.app_data.push(option.value);
        } else if option.path.is_ident("wrap") {
            let layer = string(&option.value).and_then(|text| text.parse().ok());
            self.layers.extend(layer);
        }
    }
}

fn string(value: &Expr) -> Option<&LitStr> {
    match value {
        Expr::Lit(ExprLit {
            lit: Lit::Str(text),
            ..
        }) => Some(text),
        _ => None,
    }
}

/// The inline modules with `#[scope("/prefix")]`, by their path.
pub(super) fn scope_modules(
    paths: &ActixPaths<'_>,
    file: &SourceFile,
) -> Vec<(Vec<String>, String)> {
    let mut found = Vec::new();
    if let Some(syntax) = file.parsed() {
        let mut module = file.module_path.clone();
        add_scope_modules(paths, file, &syntax.items, &mut module, &mut found);
    }
    found
}

fn add_scope_modules(
    paths: &ActixPaths<'_>,
    file: &SourceFile,
    items: &[Item],
    module: &mut Vec<String>,
    found: &mut Vec<(Vec<String>, String)>,
) {
    for item in items {
        let Item::Mod(item) = item else {
            continue;
        };
        let Some((_, items)) = &item.content else {
            continue;
        };
        if is_test_only(&item.attrs) {
            continue;
        }
        let place = Place {
            target: &file.target,
            module,
        };
        let prefix = item
            .attrs
            .iter()
            .filter(|attribute| is_scope(paths, place, attribute))
            .find_map(|attribute| attribute.parse_args::<LitStr>().ok());
        module.push(item.ident.to_string());
        if let Some(prefix) = prefix {
            found.push((module.clone(), prefix.value()));
        }
        add_scope_modules(paths, file, items, module, found);
        module.pop();
    }
}

fn is_scope(paths: &ActixPaths<'_>, place: Place<'_>, attribute: &Attribute) -> bool {
    paths
        .external_at(place, attribute.path(), |path| {
            (*path == ["actix_web", "scope"]).then_some(())
        })
        .is_some()
}

/// Whether another macro can rewrite what this function is.
pub(super) fn has_other_macro(sources: &Sources<'_>, function: usize) -> bool {
    const BUILT_IN: [&str; 10] = [
        "allow",
        "cfg",
        "deprecated",
        "doc",
        "expect",
        "inline",
        "must_use",
        "track_caller",
        "warn",
        "deny",
    ];
    sources.functions.functions[function]
        .attributes
        .iter()
        .any(|attribute| !BUILT_IN.iter().any(|name| attribute.path().is_ident(name)))
}
