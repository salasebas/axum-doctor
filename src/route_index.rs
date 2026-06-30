use crate::config::DoctorConfig;
use crate::model::{Confidence, HttpMethod, RouteIndex, RouteInfo, SourceFile, SourceIndex};
use camino::Utf8PathBuf;
use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, ExprPath, Lit, Path};

/// Build a basic Axum route index from Rust syntax.
#[must_use]
pub fn build_route_index(source_index: &mut SourceIndex, config: &DoctorConfig) -> RouteIndex {
    let symbols = FunctionSymbolIndex::new(source_index);
    let mut extracted_routes = Vec::new();
    for file in &source_index.files {
        extracted_routes.extend(extract_routes(file, config, &symbols));
    }

    for route in &extracted_routes {
        if let Some(handler_key) = &route.handler_key {
            for file in source_index.files.iter_mut().filter(|file| {
                file.package == handler_key.package && file.relative_path == handler_key.file
            }) {
                for function in &mut file.functions {
                    if function.start_line == handler_key.start_line
                        && function.name == handler_key.name
                    {
                        function.is_handler = true;
                    }
                }
            }
        }
    }

    let routes = extracted_routes
        .into_iter()
        .map(|route| route.info)
        .collect();
    RouteIndex { routes }
}

fn extract_routes(
    file: &SourceFile,
    config: &DoctorConfig,
    symbols: &FunctionSymbolIndex,
) -> Vec<ExtractedRoute> {
    let Ok(parsed) = syn::parse_file(&file.text) else {
        return Vec::new();
    };

    let mut visitor = RouteVisitor {
        file,
        config,
        symbols,
        module_path: file.module_path.clone(),
        routes: Vec::new(),
    };
    visitor.visit_file(&parsed);
    visitor.routes
}

struct RouteVisitor<'a> {
    file: &'a SourceFile,
    config: &'a DoctorConfig,
    symbols: &'a FunctionSymbolIndex,
    module_path: Vec<String>,
    routes: Vec<ExtractedRoute>,
}

impl<'ast> Visit<'ast> for RouteVisitor<'_> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let Some((_, items)) = &module.content else {
            return;
        };

        self.module_path.push(module.ident.to_string());
        for item in items {
            self.visit_item(item);
        }
        self.module_path.pop();
    }

    fn visit_expr_method_call(&mut self, method_call: &'ast ExprMethodCall) {
        syn::visit::visit_expr_method_call(self, method_call);
        if method_call.method == "route" {
            self.collect_route_call(method_call);
        }
    }
}

impl RouteVisitor<'_> {
    fn collect_route_call(&mut self, method_call: &ExprMethodCall) {
        let mut args = method_call.args.iter();
        let Some(path) = args.next().and_then(route_path_literal) else {
            return;
        };
        let Some(method_router) = args.next() else {
            return;
        };

        let mut method_calls = method_router_calls(method_router);
        if method_calls.is_empty() {
            return;
        }
        method_calls.sort_by(|left, right| {
            left.method
                .cmp(&right.method)
                .then_with(|| left.handler_path().cmp(right.handler_path()))
        });
        method_calls.dedup_by(|left, right| {
            left.method == right.method && left.handler_path() == right.handler_path()
        });

        let start = span_start(method_call.method.span());
        let route_source = span_snippet(&self.file.text, method_call.span());
        let auth_markers = auth_markers(&route_source, self.config);

        for method_call in method_calls {
            let (handler_name, handler_qualified_path, handler_key, confidence) =
                if let Some(handler) = method_call.handler {
                    let resolution =
                        self.symbols
                            .resolve(&self.file.package, &self.module_path, &handler);
                    (
                        Some(handler.display_name),
                        Some(resolution.qualified_path.unwrap_or(handler.source_path)),
                        resolution.key,
                        resolution.confidence,
                    )
                } else {
                    (None, None, None, Confidence::Low)
                };

            self.routes.push(ExtractedRoute {
                handler_key,
                info: RouteInfo {
                    package: self.file.package.clone(),
                    method: method_call.method,
                    canonical_path: canonicalize_route(&path),
                    path: path.clone(),
                    handler_name,
                    handler_qualified_path,
                    span: self.file.span_at(start.line, start.column + 1),
                    layers: Vec::new(),
                    auth_markers: auth_markers.clone(),
                    confidence,
                },
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtractedRoute {
    info: RouteInfo,
    handler_key: Option<FunctionSymbolKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MethodRouterCall {
    method: HttpMethod,
    handler: Option<HandlerReference>,
}

impl MethodRouterCall {
    fn handler_path(&self) -> &str {
        self.handler
            .as_ref()
            .map(|handler| handler.source_path.as_str())
            .unwrap_or("")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HandlerReference {
    display_name: String,
    source_path: String,
    segments: Vec<String>,
}

impl HandlerReference {
    fn from_expr(expr: &Expr) -> Option<Self> {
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

    fn is_bare(&self) -> bool {
        self.segments.len() == 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HandlerResolution {
    key: Option<FunctionSymbolKey>,
    qualified_path: Option<String>,
    confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSymbolIndex {
    symbols: Vec<FunctionSymbol>,
}

impl FunctionSymbolIndex {
    fn new(source_index: &SourceIndex) -> Self {
        let symbols = source_index
            .files
            .iter()
            .flat_map(|file| {
                file.functions.iter().map(|function| {
                    let mut qualified_path = function.module_path.clone();
                    qualified_path.push(function.name.clone());
                    FunctionSymbol {
                        package: file.package.clone(),
                        qualified_path,
                        file: file.relative_path.clone(),
                        start_line: function.start_line,
                        name: function.name.clone(),
                    }
                })
            })
            .collect();
        Self { symbols }
    }

    fn resolve(
        &self,
        package: &str,
        current_module: &[String],
        handler: &HandlerReference,
    ) -> HandlerResolution {
        let mut exact_matches = Vec::new();
        for candidate_path in candidate_paths(current_module, &handler.segments) {
            for symbol in self.symbols.iter().filter(|symbol| {
                symbol.package == package && symbol.qualified_path == candidate_path
            }) {
                push_unique_symbol(&mut exact_matches, symbol);
            }
        }

        if exact_matches.len() == 1 {
            let symbol = exact_matches[0];
            return HandlerResolution {
                key: Some(symbol.key()),
                qualified_path: Some(symbol.qualified_name()),
                confidence: Confidence::High,
            };
        }

        if handler.is_bare() {
            let mut bare_matches = Vec::new();
            for symbol in self
                .symbols
                .iter()
                .filter(|symbol| symbol.package == package && symbol.name == handler.display_name)
            {
                push_unique_symbol(&mut bare_matches, symbol);
            }

            if bare_matches.len() == 1 {
                let symbol = bare_matches[0];
                return HandlerResolution {
                    key: Some(symbol.key()),
                    qualified_path: Some(symbol.qualified_name()),
                    confidence: Confidence::Medium,
                };
            }
        }

        HandlerResolution {
            key: None,
            qualified_path: None,
            confidence: Confidence::Low,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSymbol {
    package: String,
    qualified_path: Vec<String>,
    file: Utf8PathBuf,
    start_line: usize,
    name: String,
}

impl FunctionSymbol {
    fn key(&self) -> FunctionSymbolKey {
        FunctionSymbolKey {
            package: self.package.clone(),
            file: self.file.clone(),
            start_line: self.start_line,
            name: self.name.clone(),
        }
    }

    fn qualified_name(&self) -> String {
        self.qualified_path.join("::")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSymbolKey {
    package: String,
    file: Utf8PathBuf,
    start_line: usize,
    name: String,
}

fn push_unique_symbol<'a>(symbols: &mut Vec<&'a FunctionSymbol>, symbol: &'a FunctionSymbol) {
    if !symbols.iter().any(|existing| same_symbol(existing, symbol)) {
        symbols.push(symbol);
    }
}

fn same_symbol(left: &FunctionSymbol, right: &FunctionSymbol) -> bool {
    left.package == right.package
        && left.file == right.file
        && left.start_line == right.start_line
        && left.name == right.name
}

fn route_path_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(path) => Some(path.value()),
            _ => None,
        },
        Expr::Group(group) => route_path_literal(&group.expr),
        Expr::Paren(paren) => route_path_literal(&paren.expr),
        _ => None,
    }
}

fn method_router_calls(expr: &Expr) -> Vec<MethodRouterCall> {
    match expr {
        Expr::Call(call) => method_router_function_call(call).into_iter().collect(),
        Expr::MethodCall(method_call) => {
            let mut calls = method_router_calls(&method_call.receiver);
            if let Some(method) = http_method_ident(&method_call.method) {
                calls.push(MethodRouterCall {
                    method,
                    handler: method_call
                        .args
                        .iter()
                        .next()
                        .and_then(HandlerReference::from_expr),
                });
            }
            calls
        }
        Expr::Group(group) => method_router_calls(&group.expr),
        Expr::Paren(paren) => method_router_calls(&paren.expr),
        _ => Vec::new(),
    }
}

fn method_router_function_call(call: &ExprCall) -> Option<MethodRouterCall> {
    let Expr::Path(function) = call.func.as_ref() else {
        return None;
    };
    let method = http_method_ident(&function.path.segments.last()?.ident)?;
    Some(MethodRouterCall {
        method,
        handler: call
            .args
            .iter()
            .next()
            .and_then(HandlerReference::from_expr),
    })
}

fn http_method_ident(ident: &proc_macro2::Ident) -> Option<HttpMethod> {
    if ident == "get" {
        Some(HttpMethod::Get)
    } else if ident == "post" {
        Some(HttpMethod::Post)
    } else if ident == "put" {
        Some(HttpMethod::Put)
    } else if ident == "patch" {
        Some(HttpMethod::Patch)
    } else if ident == "delete" {
        Some(HttpMethod::Delete)
    } else if ident == "head" {
        Some(HttpMethod::Head)
    } else if ident == "options" {
        Some(HttpMethod::Options)
    } else if ident == "trace" {
        Some(HttpMethod::Trace)
    } else if ident == "any" {
        Some(HttpMethod::Any)
    } else {
        None
    }
}

fn path_segments(path: &Path) -> Option<Vec<String>> {
    let segments = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>();
    (!segments.is_empty()).then_some(segments)
}

fn candidate_paths(current_module: &[String], segments: &[String]) -> Vec<Vec<String>> {
    let Some(first) = segments.first() else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    match first.as_str() {
        "crate" => push_non_empty_path(&mut candidates, &segments[1..]),
        "self" => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(&segments[1..]);
            push_non_empty_path(&mut candidates, &path);
        }
        "super" => {
            let mut path = current_module.to_vec();
            let mut index = 0;
            while segments
                .get(index)
                .is_some_and(|segment| segment == "super")
            {
                path.pop();
                index += 1;
            }
            path.extend_from_slice(&segments[index..]);
            push_non_empty_path(&mut candidates, &path);
        }
        _ if segments.len() == 1 => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &path);
        }
        _ => {
            let mut local_path = current_module.to_vec();
            local_path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &local_path);
            push_non_empty_path(&mut candidates, segments);
        }
    }

    candidates.dedup();
    candidates
}

fn push_non_empty_path(paths: &mut Vec<Vec<String>>, path: &[String]) {
    if !path.is_empty() {
        paths.push(path.to_vec());
    }
}

fn auth_markers(arguments: &str, config: &DoctorConfig) -> Vec<String> {
    config
        .detect
        .auth_extractors
        .iter()
        .chain(config.detect.auth_middleware.iter())
        .filter(|marker| arguments.contains(marker.as_str()))
        .cloned()
        .collect()
}

fn span_start(span: Span) -> proc_macro2::LineColumn {
    span.start()
}

fn span_snippet(text: &str, span: Span) -> String {
    let start = span.start();
    let end = span.end();
    if start.line == 0 || end.line == 0 || end.line < start.line {
        return String::new();
    }

    if start.line == end.line {
        return text
            .lines()
            .nth(start.line - 1)
            .and_then(|line| line.get(start.column..end.column))
            .unwrap_or_default()
            .to_string();
    }

    let mut lines = Vec::new();
    for line_number in start.line..=end.line {
        let Some(line) = text.lines().nth(line_number - 1) else {
            continue;
        };
        let segment = if line_number == start.line {
            line.get(start.column..).unwrap_or_default()
        } else if line_number == end.line {
            line.get(..end.column).unwrap_or_default()
        } else {
            line
        };
        lines.push(segment);
    }
    lines.join("\n")
}

/// Canonicalize an Axum route path for duplicate detection.
#[must_use]
pub fn canonicalize_route(path: &str) -> String {
    let mut normalized = String::new();
    let mut previous_slash = false;
    for character in path.chars() {
        if character == '/' {
            if !previous_slash {
                normalized.push(character);
            }
            previous_slash = true;
        } else {
            normalized.push(character);
            previous_slash = false;
        }
    }

    if normalized.is_empty() {
        normalized.push('/');
    }

    normalized
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                if segment.starts_with("{*") {
                    "{*}".to_string()
                } else {
                    "{}".to_string()
                }
            } else if segment.starts_with(':') {
                "{}".to_string()
            } else if segment.starts_with('*') {
                "{*}".to_string()
            } else {
                segment.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::canonicalize_route;

    #[test]
    fn canonicalizes_named_captures() {
        assert_eq!(canonicalize_route("/users/{id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/{user_id}"), "/users/{}");
        assert_eq!(canonicalize_route("/users/:id"), "/users/{}");
        assert_eq!(canonicalize_route("/files/{*path}"), "/files/{*}");
        assert_eq!(canonicalize_route("/files/*path"), "/files/{*}");
    }
}
