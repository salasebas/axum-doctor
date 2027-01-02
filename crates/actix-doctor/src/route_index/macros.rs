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
use super::names::{FunctionIds, Namespace};
use super::sources::Sources;

pub(super) struct MethodAttribute {
    pub(super) span: Span,
    pub(super) path: LitStr,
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

pub(super) fn method_attributes(
    sources: &Sources<'_>,
    function: &Function<'_>,
    prefix: &str,
) -> Vec<MethodAttribute> {
    let mut found = Vec::new();
    let is_actix = |attribute: &Attribute, expected: &str| {
        let accept = |path: &[&str]| (*path == ["actix_web", expected]).then_some(());
        sources
            .external(function, attribute.path(), Namespace::Macro, accept)
            .is_some()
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
            sources.external(function, attribute.path(), Namespace::Macro, |path| {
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
        // Actix adds the prefix only to attributes with these names, whatever they import.
        let is_prefixed = attribute
            .path()
            .get_ident()
            .is_some_and(|name| name == "ROUTE" || is_method(&name.to_string()));
        let mut route = MethodAttribute {
            span: attribute.span(),
            path: arguments.path,
            prefix: if is_prefixed { prefix } else { "" }.to_owned(),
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

pub(super) fn is_actix_macro(path: &[String]) -> bool {
    match path {
        [root, name] => {
            root == "actix_web"
                && (is_method(name)
                    || matches!(name.as_str(), "main" | "routes" | "scope" | "test"))
        }
        _ => false,
    }
}

pub(super) fn scope_prefixes(
    sources: &Sources<'_>,
    file: &SourceFile,
    ids: &FunctionIds,
) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    if let Some(syntax) = file.parsed() {
        let mut module = file.module_path.clone();
        let mut prefixes = ScopePrefixes {
            sources,
            file,
            ids,
            found: &mut found,
        };
        prefixes.add(&syntax.items, &mut module);
    }
    found
}

struct ScopePrefixes<'s, 'a> {
    sources: &'s Sources<'a>,
    file: &'s SourceFile,
    ids: &'s FunctionIds,
    found: &'s mut Vec<(usize, String)>,
}

impl ScopePrefixes<'_, '_> {
    fn add(&mut self, items: &[Item], module: &mut Vec<String>) {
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
            let mut attributes = item.attrs.iter();
            let prefix = attributes
                .find(|attribute| self.is_scope(module, attribute))
                .and_then(|attribute| attribute.parse_args::<LitStr>().ok());
            if let Some(prefix) = prefix {
                let functions = items.iter().filter_map(|item| match item {
                    Item::Fn(function) => self.ids.get(self.file, &function.block),
                    _ => None,
                });
                self.found
                    .extend(functions.map(|function| (function, prefix.value())));
            }
            module.push(item.ident.to_string());
            self.add(items, module);
            module.pop();
        }
    }

    fn is_scope(&self, module: &[String], attribute: &Attribute) -> bool {
        let accept = |path: &[&str]| (*path == ["actix_web", "scope"]).then_some(());
        self.sources
            .external_in_module(self.file, module, attribute.path(), accept)
            .is_some()
    }
}

pub(super) fn can_be_rewritten(attributes: &[Attribute]) -> bool {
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
    attributes
        .iter()
        .any(|attribute| !BUILT_IN.iter().any(|name| attribute.path().is_ident(name)))
}
