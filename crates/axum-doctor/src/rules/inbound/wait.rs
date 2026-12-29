use syn::visit::Visit;
use syn::{Block, Expr, ExprClosure, FnArg, GenericArgument, Pat, PathArguments, Stmt, Type};
use web_doctor_core::rust_rules::{is_test_only, is_test_only_expr};

use super::functions::{Function, FunctionIndex};
use super::known_calls::last_segment;
use super::production_code::{production_statements, visit_production_code};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::rules) enum Wait {
    Await(Option<String>),
    Body(&'static str),
}

impl Wait {
    pub(in crate::rules) fn reason(&self) -> String {
        match self {
            Self::Await(Some(name)) => format!("its handler awaits `{name}`"),
            Self::Await(None) => "its handler uses `.await`".to_owned(),
            Self::Body(extractor) => format!("`{extractor}` reads the request body"),
        }
    }
}

pub(super) fn handler_wait(
    index: &FunctionIndex<'_>,
    caller: &Function<'_>,
    mut handler: &Expr,
    method: &str,
    shadowed: impl Fn(&str) -> bool,
) -> Option<Wait> {
    loop {
        handler = match handler {
            Expr::Group(expr) => &expr.expr,
            Expr::Paren(expr) => &expr.expr,
            Expr::MethodCall(call)
                if call.method == "layer"
                    || call.method == "with_state"
                    || call.method == "clone" =>
            {
                &call.receiver
            }
            Expr::Path(path) => {
                if path
                    .path
                    .get_ident()
                    .is_some_and(|name| shadowed(&name.to_string()))
                {
                    return None;
                }
                let id = index.resolve(caller, &path.path)?;
                let function = &index.functions[id];
                for arg in &function.signature.inputs {
                    if let FnArg::Typed(input) = arg {
                        if let Some(wait) = extractor(index, function, input, method) {
                            return Some(wait);
                        }
                    }
                }
                let mut visitor = Awaits::new(index, function);
                if function.signature.asyncness.is_none() {
                    for input in &function.signature.inputs {
                        visitor.locals.visit_fn_arg(input);
                    }
                }
                visitor.block(function.block, function.signature.asyncness.is_none());
                return visitor.wait;
            }
            Expr::Closure(closure) => {
                return closure_wait(index, caller, closure, method, &shadowed)
            }
            _ => return None,
        }
    }
}

fn closure_wait(
    index: &FunctionIndex<'_>,
    caller: &Function<'_>,
    closure: &ExprClosure,
    method: &str,
    shadowed: &dyn Fn(&str) -> bool,
) -> Option<Wait> {
    for pat in &closure.inputs {
        if let Pat::Type(input) = pat {
            if let Some(wait) = extractor(index, caller, input, method) {
                return Some(wait);
            }
        }
    }
    let mut visitor = Awaits::new(index, caller);
    visitor.shadowed = shadowed;
    for input in &closure.inputs {
        visitor.locals.visit_pat(input);
    }
    if closure.asyncness.is_some() {
        visitor.visit_expr(&closure.body);
    } else {
        visitor.returned_future(&closure.body);
    }
    visitor.wait
}

fn extractor(
    index: &FunctionIndex<'_>,
    function: &Function<'_>,
    input: &syn::PatType,
    method: &str,
) -> Option<Wait> {
    if is_test_only(&input.attrs) {
        return None;
    }
    body(index, function, &input.ty, method)
}

fn body(
    index: &FunctionIndex<'_>,
    function: &Function<'_>,
    ty: &Type,
    method: &str,
) -> Option<Wait> {
    let Type::Path(ty) = ty else { return None };
    let path = index.canonical_path(function, &ty.path);
    let (name, module) = path.split_last()?;
    let module = module.join("::");
    let extractor = match (module.as_str(), name.as_str()) {
        ("" | "axum" | "axum::extract", "Json") => "Json",
        ("" | "axum" | "axum::extract", "Form") if !matches!(method, "get" | "routes") => "Form",
        ("" | "axum::extract", "RawForm") if !matches!(method, "get" | "routes") => "RawForm",
        ("" | "bytes" | "axum::body", "Bytes") => "Bytes",
        ("" | "bytes", "BytesMut") => "BytesMut",
        ("" | "std::string" | "alloc::string", "String") => "String",
        ("" | "std::option" | "core::option", "Option")
        | ("" | "std::result" | "core::result", "Result") => {
            let PathArguments::AngleBracketed(args) = &ty.path.segments.last()?.arguments else {
                return None;
            };
            let GenericArgument::Type(inner) = args.args.first()? else {
                return None;
            };
            return body(index, function, inner, method);
        }
        _ => return None,
    };
    Some(Wait::Body(extractor))
}

#[derive(Default)]
struct Bindings(Vec<String>);

impl Visit<'_> for Bindings {
    fn visit_pat_ident(&mut self, pat: &syn::PatIdent) {
        self.0.push(pat.ident.to_string());
    }
}

struct Awaits<'a> {
    index: &'a FunctionIndex<'a>,
    function: &'a Function<'a>,
    wait: Option<Wait>,
    shadowed: &'a dyn Fn(&str) -> bool,
    locals: Bindings,
}

impl<'a> Awaits<'a> {
    fn new(index: &'a FunctionIndex<'a>, function: &'a Function<'a>) -> Self {
        Self {
            index,
            function,
            wait: None,
            shadowed: &|_| false,
            locals: Bindings::default(),
        }
    }

    fn block(&mut self, block: &Block, returns_future: bool) {
        let depth = self.locals.0.len();
        let mut statements = production_statements(block).peekable();
        while let Some(statement) = statements.next() {
            if returns_future && statements.peek().is_none() {
                if let Stmt::Expr(expr, None) = statement {
                    self.returned_future(expr);
                    break;
                }
            }
            if returns_future {
                if let Stmt::Local(local) = statement {
                    self.locals.visit_pat(&local.pat);
                }
            }
            self.visit_stmt(statement);
            if self.wait.is_some() || matches!(statement, Stmt::Expr(Expr::Return(_), _)) {
                break;
            }
        }
        self.locals.0.truncate(depth);
    }

    fn returned_future(&mut self, expr: &Expr) {
        match expr {
            Expr::Async(expr) => self.visit_block(&expr.block),
            Expr::Block(expr) => self.block(&expr.block, true),
            Expr::Paren(expr) => self.returned_future(&expr.expr),
            Expr::Group(expr) => self.returned_future(&expr.expr),
            Expr::Call(call) => {
                if let Expr::Path(path) = call.func.as_ref() {
                    if let Some(name) = path.path.get_ident() {
                        let name = name.to_string();
                        if (self.shadowed)(&name) || self.locals.0.contains(&name) {
                            return;
                        }
                    }
                    if let Some(id) = self.index.resolve(self.function, &path.path) {
                        let function = &self.index.functions[id];
                        if function.signature.asyncness.is_some() {
                            let mut callee = Awaits::new(self.index, function);
                            callee.visit_block(function.block);
                            self.wait = callee.wait;
                        }
                    }
                }
            }
            _ => self.visit_expr(expr),
        }
    }

    fn ready(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else { return false };
        let Expr::Path(path) = call.func.as_ref() else {
            return false;
        };
        let path = self.index.canonical_path(self.function, &path.path);
        matches!(path.as_slice(), [root, module, name]
            if matches!(root.as_str(), "std" | "core" | "futures" | "futures_util")
                && module == "future" && name == "ready")
    }
}

impl<'ast> Visit<'ast> for Awaits<'_> {
    visit_production_code!('ast);

    fn visit_block(&mut self, block: &'ast Block) {
        self.block(block, false);
    }

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if self.wait.is_some() || is_test_only_expr(expr) {
            return;
        }
        match expr {
            Expr::Async(_) | Expr::Closure(_) => {}
            Expr::Await(expr) if !self.ready(&expr.base) => {
                self.wait = Some(Wait::Await(match expr.base.as_ref() {
                    Expr::MethodCall(call) => Some(call.method.to_string()),
                    Expr::Call(call) => match call.func.as_ref() {
                        Expr::Path(path) => Some(last_segment(&path.path)),
                        _ => None,
                    },
                    _ => None,
                }));
            }
            _ => syn::visit::visit_expr(self, expr),
        }
    }
}
