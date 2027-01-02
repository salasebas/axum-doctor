use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{LineColumn, Span};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    BinOp, Expr, ExprBinary, ExprCall, ExprIndex, ExprMethodCall, FnArg, GenericArgument, Lit, Pat,
    PathArguments, Type,
};
use web_doctor_core::rust_rules::visit_macro_arguments;
use web_doctor_core::Diagnostic;
use web_doctor_engine::config::DoctorConfig;
use web_doctor_engine::identifiers::{identifiers, production_identifiers};
use web_doctor_engine::model::{PackageInfo, SourceFile, SourceTarget};
use web_doctor_engine::resolution::Handlers;
use web_doctor_engine::source_index::{function_start, ungrouped_expression};

use crate::routes::RouteInfo;
use crate::rule::{RuleContext, RuleMetadata};

use super::helpers::{base, location, path_matches_public};
use super::inbound::Application;
use super::AXUM;

const AUTH_CRATES: [&str; 10] = [
    "axum_jwt_auth",
    "axum_keycloak_auth",
    "axum_login",
    "axum_session",
    "axum_session_auth",
    "jsonwebtoken",
    "jwt_authorizer",
    "jwt_simple",
    "tower_cookies",
    "tower_sessions",
];
const CREDENTIAL_TYPES: [&str; 4] = [
    "Authorization",
    "CookieJar",
    "PrivateCookieJar",
    "SignedCookieJar",
];

pub(super) fn check_application_without_auth(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let members = context
        .project
        .workspace
        .packages
        .iter()
        .map(|package| (package.name.as_str(), package))
        .collect::<BTreeMap<_, _>>();
    let mut reported = BTreeSet::new();
    context
        .project
        .applications()
        .iter()
        .filter_map(|application| {
            let served = served_routes(context, application)?;
            let mut routes = mutating_routes(context, &served);
            routes.retain(|route| !reported.contains(&location(&route.span)));
            let owned = routes
                .iter()
                .find(|route| route.package == application.package);
            let route = *owned.or(routes.first())?;
            if may_authenticate(context, application, &members, &served) {
                return None;
            }
            reported.extend(routes.iter().map(|route| location(&route.span)));
            let name = &application.binary;
            let example = format!("{} {}", route.method.as_str(), route.path);
            let message = match routes.len() {
                1 => format!("No authentication found in `{name}`. `{example}` changes data."),
                count => format!(
                    "No authentication found in `{name}`. It has {count} routes that change data, such as `{example}`."
                ),
            };
            Some(
                base(metadata)
                    .package(application.package.clone())
                    .span(route.span.clone())
                    .message(message)
                    .evidence("route", example)
                    .help(metadata.remediation)
                    .fingerprint(application.fingerprint(metadata.id))
                    .build(),
            )
        })
        .collect()
}

fn served_routes<'a>(
    context: &RuleContext<'a, '_>,
    application: &Application,
) -> Option<Vec<&'a RouteInfo>> {
    let services = application.network_services()?;
    let served = services
        .iter()
        .flat_map(|service| &service.routes)
        .map(|route| location(&route.span))
        .collect::<BTreeSet<_>>();
    let routes = context.project.route_index.routes.iter();
    Some(
        routes
            .filter(|route| served.contains(&location(&route.span)))
            .collect(),
    )
}

fn mutating_routes<'a>(
    context: &RuleContext<'_, '_>,
    served: &[&'a RouteInfo],
) -> Vec<&'a RouteInfo> {
    let mut seen = BTreeSet::new();
    served
        .iter()
        .copied()
        .filter(|route| route.method.is_mutating())
        .filter(|route| {
            !context
                .config
                .detect
                .public_paths
                .iter()
                .any(|path| path_matches_public(&route.path, path))
        })
        .filter(|route| seen.insert((route.method.as_str(), &route.path)))
        .collect()
}

fn local_dependencies<'a>(
    members: &BTreeMap<&'a str, &'a PackageInfo>,
    root: &'a str,
) -> BTreeSet<&'a str> {
    let mut found = BTreeSet::from([root]);
    let mut pending = vec![root];
    while let Some(package) = pending.pop().and_then(|name| members.get(name)) {
        for dependency in &package.direct_dependencies {
            let dependency = dependency.as_str();
            if members.contains_key(dependency) && found.insert(dependency) {
                pending.push(dependency);
            }
        }
    }
    found
}

fn may_authenticate(
    context: &RuleContext<'_, '_>,
    application: &Application,
    members: &BTreeMap<&str, &PackageInfo>,
    served: &[&RouteInfo],
) -> bool {
    let project = context.project;
    let packages = local_dependencies(members, &application.package);
    let selected = &project.workspace.selected_packages;
    let is_scanned = packages
        .iter()
        .all(|name| selected.iter().any(|other| other == name) || !members[name].depends_on(AXUM));
    !is_scanned
        || served.iter().any(|route| !route.auth_markers.is_empty())
        || project
            .source_index
            .production_files()
            .filter(|file| packages.contains(file.package.as_str()))
            .filter(|file| {
                !matches!(file.target, SourceTarget::Binary(_)) || file.target == application.target
            })
            .any(|file| has_authentication(file, &project.handlers, context.config))
}

fn has_authentication(file: &SourceFile, handlers: &Handlers, config: &DoctorConfig) -> bool {
    let imports_auth_crate = file
        .uses
        .iter()
        .filter(|import| !import.test_only)
        .any(|import| is_auth_crate(import.target.first()));
    if imports_auth_crate {
        return true;
    }
    let Some(syntax) = file.parsed() else {
        return false;
    };
    let mut evidence = Evidence {
        file,
        markers: config
            .detect
            .auth_extractors
            .iter()
            .chain(&config.detect.auth_middleware)
            .map(String::as_str)
            .collect(),
        handlers: handlers
            .in_file(file)
            .map(|function| function.range.start)
            .collect(),
        found: false,
    };
    evidence.visit_file(syntax);
    evidence.found
}

struct Evidence<'a> {
    file: &'a SourceFile,
    markers: BTreeSet<&'a str>,
    handlers: BTreeSet<LineColumn>,
    found: bool,
}

impl Evidence<'_> {
    fn record(&mut self, span: Span) {
        self.found |= !self.file.test_code.contains(span);
    }

    fn mentions_auth(&self, syntax: &impl quote::ToTokens) -> bool {
        production_identifiers(syntax, &self.file.test_code)
            .iter()
            .any(|name| is_auth_name(name))
    }
}

impl<'ast> Visit<'ast> for Evidence<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if !self.found {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_use(&mut self, _: &'ast syn::ItemUse) {}

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if self.handlers.contains(&function_start(function).start()) {
            for input in &function.sig.inputs {
                if let FnArg::Typed(input) = input {
                    if is_auth_extractor(&input.ty) {
                        self.record(input.ty.span());
                    }
                }
            }
        }
        visit::visit_item_fn(self, function);
    }

    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        self.visit_path(attribute.path());
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let names = path.segments.iter().map(|part| part.ident.unraw());
        for (index, name) in names.map(|name| name.to_string()).enumerate() {
            let is_evidence = self.markers.contains(name.as_str())
                || CREDENTIAL_TYPES.contains(&name.as_str())
                || (index == 0 && path.segments.len() > 1 && is_auth_crate(Some(&name)));
            if is_evidence {
                self.record(path.segments[index].ident.span());
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if let Some(last) = path.path.segments.last() {
            if last.ident == "UNAUTHORIZED" || last.ident == "FORBIDDEN" {
                self.record(last.ident.span());
            }
        }
        visit::visit_expr_path(self, path);
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        if !matches!(pat, Pat::Path(_)) {
            visit::visit_pat(self, pat);
        }
    }

    fn visit_expr_binary(&mut self, expr: &'ast ExprBinary) {
        let compares = matches!(expr.op, BinOp::Eq(_) | BinOp::Ne(_));
        for side in [&expr.left, &expr.right] {
            if !(compares && matches!(ungrouped_expression(side), Expr::Path(_))) {
                self.visit_expr(side);
            }
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(function) = call.func.as_ref() {
            let name = last_name(&function.path);
            let is_middleware = name.starts_with("from_fn") && self.mentions_auth(&call.args);
            let answers_status = matches!(name.as_str(), "from_u16" | "try_from")
                && call.args.iter().any(is_rejected_status);
            let writes = ["set", "insert", "append", "add", "with"]
                .iter()
                .any(|prefix| name.starts_with(prefix));
            let reads_header = !writes
                && call.args.iter().any(mentions_headers)
                && call.args.iter().any(names_credential);
            if is_middleware || answers_status || reads_header {
                self.record(call.paren_token.span.open());
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let name = call.method.to_string();
        let is_evidence = match name.as_str() {
            "layer" | "route_layer" => self.mentions_auth(&call.args),
            "get" | "get_all" | "contains_key" | "remove" => {
                mentions_headers(&call.receiver) && call.args.first().is_some_and(names_credential)
            }
            _ => false,
        };
        if is_evidence {
            self.record(call.method.span());
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_index(&mut self, index: &'ast ExprIndex) {
        if mentions_headers(&index.expr) && names_credential(&index.index) {
            self.record(index.bracket_token.span.open());
        }
        visit::visit_expr_index(self, index);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        self.visit_path(&invocation.path);
        for name in identifiers(invocation.tokens.clone()) {
            if self.markers.contains(name.unraw().to_string().as_str()) {
                self.record(name.span());
            }
        }
        let name = last_name(&invocation.path);
        if name != "matches" && !name.contains("assert") {
            visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
        }
    }
}

fn is_auth_crate(name: Option<&String>) -> bool {
    name.is_some_and(|name| AUTH_CRATES.contains(&name.as_str()))
}

fn is_auth_extractor(ty: &Type) -> bool {
    let Type::Path(ty) = ty else {
        return false;
    };
    let Some(last) = ty.path.segments.last() else {
        return false;
    };
    if is_auth_name(&last.ident.to_string()) {
        return true;
    }
    let holds_extractor = ["Extension", "Option", "Result", "TypedHeader"]
        .iter()
        .any(|name| last.ident == name);
    match &last.arguments {
        PathArguments::AngleBracketed(args) if holds_extractor => args
            .args
            .iter()
            .any(|arg| matches!(arg, GenericArgument::Type(ty) if is_auth_extractor(ty))),
        _ => false,
    }
}

fn is_auth_name(name: &str) -> bool {
    let is_constant = !name.contains(|c: char| c.is_ascii_lowercase());
    !is_constant
        && words(name).iter().any(|word| {
            (word.starts_with("auth") && !matches!(word.as_str(), "author" | "authors"))
                || word.starts_with("oauth")
                || matches!(
                    word.as_str(),
                    "bearer" | "claims" | "jwt" | "login" | "oidc" | "session"
                )
        })
}

fn is_rejected_status(expr: &Expr) -> bool {
    matches!(ungrouped_expression(expr), Expr::Lit(literal)
        if matches!(&literal.lit, Lit::Int(code) if matches!(code.base10_digits(), "401" | "403")))
}

fn mentions_headers(expr: &Expr) -> bool {
    identifiers(quote::ToTokens::to_token_stream(expr))
        .iter()
        .any(|name| name.to_string().to_ascii_lowercase().contains("header"))
}

fn names_credential(expr: &Expr) -> bool {
    let name = match ungrouped_expression(expr) {
        Expr::Reference(reference) => return names_credential(&reference.expr),
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(name) => name.value(),
            _ => return false,
        },
        Expr::Path(path) => last_name(&path.path),
        _ => return false,
    };
    let name = name.to_ascii_lowercase().replace('_', "-");
    !["csrf", "xsrf", "user-agent"]
        .iter()
        .any(|other| name.contains(other))
        && [
            "auth",
            "token",
            "cookie",
            "api-key",
            "apikey",
            "secret",
            "session",
            "signature",
            "credential",
            "password",
            "user",
        ]
        .iter()
        .any(|credential| name.contains(credential))
}

fn last_name(path: &syn::Path) -> String {
    path.segments
        .last()
        .map(|part| part.ident.unraw().to_string())
        .unwrap_or_default()
}

fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut after_lowercase = false;
    for c in name.chars() {
        if c == '_' || (c.is_ascii_uppercase() && after_lowercase) {
            words.push(String::new());
        }
        if c != '_' {
            if let Some(word) = words.last_mut() {
                word.push(c.to_ascii_lowercase());
            }
        }
        after_lowercase = c.is_ascii_lowercase();
    }
    words
}
