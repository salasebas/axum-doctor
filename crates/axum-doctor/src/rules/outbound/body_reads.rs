use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::LineColumn;
use syn::visit::{self, Visit};
use syn::{
    Block, Expr, ExprMethodCall, Fields, GenericArgument, Ident, Pat, PathArguments, ReturnType,
    Stmt, Type,
};

use crate::model::ProjectSnapshot;

pub(super) fn reads_body(method: &Ident) -> bool {
    method == "json" || reads_raw_body(method)
}

fn reads_raw_body(method: &Ident) -> bool {
    ["text", "bytes", "bytes_stream", "chunk", "copy_to"]
        .iter()
        .any(|name| method == name)
}

#[derive(Default)]
pub(super) struct PayloadTypes(BTreeMap<String, bool>);

impl PayloadTypes {
    pub(super) fn new(project: &ProjectSnapshot, package: &str) -> Self {
        let mut types = Self::default();
        for file in project.source_index.production_files() {
            if let (true, Some(syntax)) = (file.package == package, file.parsed()) {
                types.visit_file(syntax);
            }
        }
        types
    }

    fn hides_error(&self, ty: &Type) -> bool {
        let Type::Path(path) = ty else { return false };
        let Some(name) = path.path.segments.last() else {
            return false;
        };
        match name.ident.to_string().as_str() {
            "Vec" | "String" | "bool" | "u32" | "u64" | "usize" | "i32" | "i64" | "f64" => true,
            name => self.0.get(name).copied().unwrap_or(false),
        }
    }
}

impl<'ast> Visit<'ast> for PayloadTypes {
    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let hides_error = match &item.fields {
            Fields::Named(fields) => !fields
                .named
                .iter()
                .filter_map(|field| field.ident.as_ref())
                .any(describes_outcome),
            Fields::Unnamed(_) | Fields::Unit => false,
        };
        self.0
            .entry(item.ident.to_string())
            .and_modify(|known| *known &= hides_error)
            .or_insert(hides_error);
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        self.0.insert(item.ident.to_string(), false);
    }
}

fn describes_outcome(field: &Ident) -> bool {
    let name = field.to_string().to_ascii_lowercase();
    name.contains("err")
        || [
            "ok", "success", "status", "code", "message", "msg", "reason",
        ]
        .contains(&name.as_str())
}

#[derive(Clone, Copy, Default)]
struct Target<'a> {
    ty: Option<&'a Type>,
    handles_failure: bool,
}

pub(super) struct BodyReads<'a> {
    types: &'a PayloadTypes,
    target: Target<'a>,
    parses_text: bool,
    raw: BTreeSet<LineColumn>,
    unchecked: BTreeSet<LineColumn>,
}

impl<'a> BodyReads<'a> {
    pub(super) fn find(types: &'a PayloadTypes, output: &'a ReturnType, block: &'a Block) -> Self {
        let mut reads = Self {
            types,
            target: Target::default(),
            parses_text: false,
            raw: BTreeSet::new(),
            unchecked: BTreeSet::new(),
        };
        let returned = Target {
            ty: match output {
                ReturnType::Type(_, ty) => success_type(ty),
                ReturnType::Default => None,
            },
            handles_failure: false,
        };
        for statement in &block.stmts {
            if let Stmt::Expr(tail, None) = statement {
                reads.expect(returned, tail);
            } else {
                reads.visit_stmt(statement);
            }
        }
        reads
    }

    pub(super) fn accepts_error_page(&self, method: &Ident) -> bool {
        let position = method.span().start();
        self.unchecked.contains(&position) || !self.parses_text && self.raw.contains(&position)
    }

    fn expect(&mut self, target: Target<'a>, expr: &'a Expr) {
        self.target = target;
        self.visit_expr(expr);
        self.target = Target::default();
    }

    fn method(&mut self, target: Target<'a>, call: &'a ExprMethodCall) {
        if reads_body(&call.method) {
            let position = call.method.span().start();
            if reads_raw_body(&call.method) {
                self.raw.insert(position);
            } else {
                let ty = call.turbofish.as_ref().map_or(target.ty, |generics| {
                    generics.args.iter().find_map(type_argument)
                });
                if !target.handles_failure && ty.is_some_and(|ty| self.types.hides_error(ty)) {
                    self.unchecked.insert(position);
                }
            }
        }
        let receiver = match call.method.to_string().as_str() {
            "map_err" | "context" | "with_context" | "wrap_err" | "wrap_err_with" | "unwrap"
            | "expect" | "inspect_err" => target,
            _ => Target {
                ty: None,
                handles_failure: true,
            },
        };
        self.expect(receiver, &call.receiver);
        for arg in &call.args {
            self.visit_expr(arg);
        }
    }
}

fn type_argument(argument: &GenericArgument) -> Option<&Type> {
    match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    }
}

fn success_type(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else { return None };
    let result = path.path.segments.last()?;
    let PathArguments::AngleBracketed(arguments) = &result.arguments else {
        return None;
    };
    (result.ident.to_string().ends_with("Result"))
        .then(|| arguments.args.iter().find_map(type_argument))
        .flatten()
}

impl<'a> Visit<'a> for BodyReads<'a> {
    fn visit_item(&mut self, _: &'a syn::Item) {}

    fn visit_local(&mut self, local: &'a syn::Local) {
        let Some(init) = &local.init else { return };
        let ty = match &local.pat {
            Pat::Type(pat) => Some(pat.ty.as_ref()),
            _ => None,
        };
        let handles_failure = init.diverge.is_some();
        self.expect(
            Target {
                ty,
                handles_failure,
            },
            &init.expr,
        );
        if let Some((_, diverge)) = &init.diverge {
            self.visit_expr(diverge);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let target = std::mem::take(&mut self.target);
        match expr {
            Expr::Await(node) => self.expect(target, &node.base),
            Expr::Try(node) => self.expect(target, &node.expr),
            Expr::Paren(node) => self.expect(target, &node.expr),
            Expr::MethodCall(call) => self.method(target, call),
            Expr::Call(call) => {
                if let Expr::Path(function) = call.func.as_ref() {
                    let name = function.path.segments.last().map(|name| &name.ident);
                    if name.is_some_and(|name| name == "Ok") && call.args.len() == 1 {
                        return self.expect(target, &call.args[0]);
                    }
                    self.parses_text |= name.is_some_and(|name| {
                        ["from_str", "from_slice", "from_reader"]
                            .iter()
                            .any(|parser| name == parser)
                    });
                }
                visit::visit_expr(self, expr);
            }
            Expr::Let(node) => self.visit_handled(&node.expr),
            Expr::Match(node) => {
                self.visit_handled(&node.expr);
                for arm in &node.arms {
                    self.visit_arm(arm);
                }
            }
            _ => visit::visit_expr(self, expr),
        }
    }
}

impl<'a> BodyReads<'a> {
    fn visit_handled(&mut self, expr: &'a Expr) {
        let handled = Target {
            ty: None,
            handles_failure: true,
        };
        self.expect(handled, expr);
    }
}
