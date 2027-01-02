use std::ops::Range;

use proc_macro2::LineColumn;
use syn::visit::{self, Visit};
use syn::{
    Expr, ExprCall, ExprMethodCall, FnArg, GenericArgument, Ident, Pat, Path, PathArguments,
    ReturnType, Type,
};
use web_doctor_core::rust_rules::{is_test_only, is_test_only_expr, visit_macro_arguments};

use crate::model::SourceFile;
use crate::rules::RuleProject;
use crate::source_index::LocalValues;

use super::functions::{Function, FunctionIndex};
use super::known_calls::last_segment;
use super::production_code::is_test_statement;

pub(in crate::rules) struct RequestFunction<'p> {
    pub(in crate::rules) file: &'p SourceFile,
    pub(in crate::rules) range: Range<LineColumn>,
    pub(in crate::rules) is_handler: bool,
}

pub(in crate::rules) fn request_functions<'a>(
    project: &'a RuleProject<'_>,
) -> Vec<RequestFunction<'a>> {
    let index = project.functions();
    let handlers = &project.inbound().request_handlers;
    let mut reached = handlers.clone();
    let mut pending = handlers.iter().copied().collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        for callee in callees(index, &index.functions[id]) {
            if reached.insert(callee) {
                pending.push(callee);
            }
        }
    }
    reached
        .into_iter()
        .map(|id| RequestFunction {
            file: index.functions[id].file,
            range: index.functions[id].range.clone(),
            is_handler: handlers.contains(&id),
        })
        .collect()
}

fn callees<'p>(index: &FunctionIndex<'p>, function: &Function<'p>) -> Vec<usize> {
    let mut callees = Callees {
        index,
        function,
        types: Vec::new(),
        values: LocalValues::default(),
        found: Vec::new(),
    };
    for input in &function.signature.inputs {
        if let FnArg::Typed(input) = input {
            callees.bind_typed(&input.pat, &input.ty);
        }
    }
    callees.visit_block(function.block);
    callees.found
}

/// A type and the function whose imports give its path a meaning.
struct Named<'a, 'p> {
    scope: &'a Function<'p>,
    path: Path,
}

struct Callees<'a, 'p> {
    index: &'a FunctionIndex<'p>,
    function: &'a Function<'p>,
    types: Vec<Named<'a, 'p>>,
    values: LocalValues,
    found: Vec<usize>,
}

impl<'a, 'p> Callees<'a, 'p> {
    fn bind_typed(&mut self, pat: &Pat, ty: &Type) {
        match (pat, ty) {
            (Pat::TupleStruct(pat), Type::Path(ty))
                if pat.elems.len() == 1 && last_segment(&pat.path) == last_segment(&ty.path) =>
            {
                match first_argument(&ty.path) {
                    Some(inner) => self.bind_typed(&pat.elems[0], inner),
                    None => self.values.bind(&pat.elems[0], None),
                }
            }
            _ => {
                let ty = self.named(self.function, ty);
                self.values.bind(pat, ty);
            }
        }
    }

    fn named(&mut self, scope: &'a Function<'p>, ty: &Type) -> Option<usize> {
        match ty {
            Type::Reference(ty) => self.named(scope, &ty.elem),
            Type::Path(ty) if ty.qself.is_none() => {
                match (last_segment(&ty.path).as_str(), first_argument(&ty.path)) {
                    ("Arc" | "Box" | "Option" | "Rc" | "Result", Some(inner)) => {
                        self.named(scope, inner)
                    }
                    _ => {
                        let path = ty.path.clone();
                        self.types.push(Named { scope, path });
                        Some(self.types.len() - 1)
                    }
                }
            }
            _ => None,
        }
    }

    fn built_type(&mut self, expr: &Expr) -> Option<usize> {
        match expr {
            Expr::Await(expr) => self.built_type(&expr.base),
            Expr::Paren(expr) => self.built_type(&expr.expr),
            Expr::Reference(expr) => self.built_type(&expr.expr),
            Expr::Try(expr) => self.built_type(&expr.expr),
            Expr::Path(_) => self.values.get(expr),
            Expr::MethodCall(call)
                if matches!(
                    call.method.to_string().as_str(),
                    "clone" | "expect" | "unwrap"
                ) =>
            {
                self.built_type(&call.receiver)
            }
            Expr::Struct(value) => {
                let path = value.path.clone();
                let scope = self.function;
                self.types.push(Named { scope, path });
                Some(self.types.len() - 1)
            }
            Expr::Call(call) => {
                let Expr::Path(function) = call.func.as_ref() else {
                    return None;
                };
                let id = self.index.resolve(self.function, &function.path)?;
                let function = &self.index.functions[id];
                match &function.signature.output {
                    ReturnType::Type(_, ty) => self.named(function, ty),
                    ReturnType::Default => None,
                }
            }
            _ => None,
        }
    }

    fn method(&self, call: &ExprMethodCall) -> Option<usize> {
        let is_self =
            matches!(call.receiver.as_ref(), Expr::Path(path) if path.path.is_ident("self"));
        let (scope, mut path) = if is_self {
            (
                self.function,
                Path::from(Ident::new("Self", call.method.span())),
            )
        } else {
            let Named { scope, path } = &self.types[self.values.get(&call.receiver)?];
            (*scope, path.clone())
        };
        path.segments.push(call.method.clone().into());
        self.index.resolve(scope, &path)
    }

    fn scoped(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = self.values.clone();
        visit(self);
        self.values = outer;
    }
}

fn first_argument(path: &Path) -> Option<&Type> {
    let PathArguments::AngleBracketed(args) = &path.segments.last()?.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| match arg {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

impl<'ast> Visit<'ast> for Callees<'_, '_> {
    fn visit_stmt(&mut self, statement: &'ast syn::Stmt) {
        if !is_test_statement(statement) {
            visit::visit_stmt(self, statement);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !is_test_only(&arm.attrs) {
            self.scoped(|callees| visit::visit_arm(callees, arm));
        }
    }

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if !is_test_only_expr(expr) {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.scoped(|callees| visit::visit_block(callees, block));
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.scoped(|callees| visit::visit_expr_closure(callees, closure));
    }

    fn visit_expr_if(&mut self, expr: &'ast syn::ExprIf) {
        self.scoped(|callees| visit::visit_expr_if(callees, expr));
    }

    fn visit_expr_while(&mut self, expr: &'ast syn::ExprWhile) {
        self.scoped(|callees| visit::visit_expr_while(callees, expr));
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast syn::ExprForLoop) {
        self.scoped(|callees| visit::visit_expr_for_loop(callees, expr));
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        self.values.bind(pat, None);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        let init = local.init.as_ref();
        if let Some(init) = init {
            visit::visit_local_init(self, init);
        }
        match &local.pat {
            Pat::Type(pat) => self.bind_typed(&pat.pat, &pat.ty),
            pat => {
                let ty = init.and_then(|init| self.built_type(&init.expr));
                self.values.bind(pat, ty);
            }
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(path) = call.func.as_ref() {
            self.found
                .extend(self.index.resolve(self.function, &path.path));
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        self.found.extend(self.method(call));
        self.visit_expr(&call.receiver);
        if call.method != "get_or_init" && call.method != "get_or_try_init" {
            for arg in &call.args {
                self.visit_expr(arg);
            }
        }
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
    }
}
