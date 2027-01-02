use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8Path;
use proc_macro2::{LineColumn, Span};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, ExprMethodCall, FnArg, Item, Local, Path, Type};
use web_doctor_core::rust_rules::visit_macro_arguments;

use crate::model::SourceFile;
use crate::rules::RuleProject;
use crate::source_index::{call_span, ungrouped_expression, LocalValues};

use super::functions::{Function, FunctionIndex};
use super::production_code::visit_production_code;

const SOURCE_MARKERS: [&str; 8] = [
    "argon2",
    "bcrypt",
    "scrypt",
    "pbkdf2",
    "password_auth",
    "process",
    "sleep",
    "reqwest",
];

pub(in crate::rules) struct BlockingCall<'p> {
    pub(in crate::rules) file: &'p SourceFile,
    pub(in crate::rules) span: Span,
    pub(in crate::rules) work: BlockingWork,
    pub(in crate::rules) handler: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::rules) enum BlockingWork {
    PasswordHash,
    ChildProcess,
    ThreadSleep,
    HttpRequest,
}

impl BlockingWork {
    pub(in crate::rules) const fn description(self) -> &'static str {
        match self {
            Self::PasswordHash => "Password hashing",
            Self::ChildProcess => "Waiting for `std::process::Command`",
            Self::ThreadSleep => "`std::thread::sleep`",
            Self::HttpRequest => "`reqwest::blocking`",
        }
    }

    pub(in crate::rules) const fn help(self) -> &'static str {
        match self {
            Self::PasswordHash => "Run the hash inside `tokio::task::spawn_blocking`.",
            Self::ChildProcess => "Use `tokio::process::Command` and await the result.",
            Self::ThreadSleep => "Use `tokio::time::sleep(...).await`.",
            Self::HttpRequest => "Use the async `reqwest::Client`.",
        }
    }

    fn of_function(path: &[String]) -> Option<Self> {
        let path = path.iter().map(String::as_str).collect::<Vec<_>>();
        match path.as_slice() {
            ["std", "thread", "sleep"] => Some(Self::ThreadSleep),
            ["reqwest", "blocking", ..] => Some(Self::HttpRequest),
            ["argon2", "hash_encoded" | "hash_raw" | "verify_encoded" | "verify_raw"]
            | ["bcrypt", "hash" | "hash_with_result" | "hash_with_salt" | "verify"]
            | ["password_auth", "generate_hash" | "verify_password"]
            | ["pbkdf2", "pbkdf2" | "pbkdf2_hmac" | "pbkdf2_hmac_array"]
            | ["scrypt", "scrypt"] => Some(Self::PasswordHash),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receiver {
    Command,
    Hasher,
}

impl Receiver {
    fn of_type(path: &[String]) -> Option<Self> {
        let path = path.iter().map(String::as_str).collect::<Vec<_>>();
        match path.as_slice() {
            ["std", "process", "Command"] => Some(Self::Command),
            ["argon2", "Argon2"] | ["scrypt", "Scrypt"] | ["pbkdf2", "Pbkdf2"] => {
                Some(Self::Hasher)
            }
            _ => None,
        }
    }

    fn keeps(self, method: &str) -> bool {
        match self {
            Self::Command => matches!(
                method,
                "arg"
                    | "args"
                    | "current_dir"
                    | "env"
                    | "env_clear"
                    | "env_remove"
                    | "envs"
                    | "stderr"
                    | "stdin"
                    | "stdout"
            ),
            Self::Hasher => matches!(method, "clone" | "expect" | "unwrap"),
        }
    }

    fn work(self, method: &str) -> Option<BlockingWork> {
        match (self, method) {
            (Self::Command, "output" | "status") => Some(BlockingWork::ChildProcess),
            (
                Self::Hasher,
                "hash_password"
                | "hash_password_customized"
                | "hash_password_into"
                | "hash_password_with_salt"
                | "verify_password",
            ) => Some(BlockingWork::PasswordHash),
            _ => None,
        }
    }
}

pub(in crate::rules) fn blocking_calls<'a>(project: &'a RuleProject<'_>) -> Vec<BlockingCall<'a>> {
    let may_block = project.source_index.production_files().any(|file| {
        SOURCE_MARKERS
            .iter()
            .any(|marker| file.text.contains(marker))
    });
    if !may_block {
        return Vec::new();
    }
    let index = project.functions();
    let mut code = BTreeMap::new();
    let handlers = &project.inbound().request_handlers;
    let mut pending = handlers
        .iter()
        .rev()
        .map(|id| (*id, *id))
        .collect::<Vec<_>>();
    let mut visited = BTreeSet::new();
    let mut reported = BTreeSet::new();
    let mut found = BTreeMap::new();
    while let Some((id, handler)) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        let function = &index.functions[id];
        for (span, step) in steps(index, &mut code, id).to_vec() {
            let reached = reached_work(index, &mut code, step);
            pending.extend(reached.async_callees.into_iter().map(|id| (id, handler)));
            let mut operations = reached.blocking;
            operations.retain(|operation| reported.insert((operation.file, operation.start)));
            let Some(Operation { work, .. }) = operations.first().copied() else {
                continue;
            };
            let start = span.start();
            found
                .entry((&function.file.relative_path, start.line, start.column))
                .or_insert_with(|| BlockingCall {
                    file: function.file,
                    span,
                    work,
                    handler: index.functions[handler].signature.ident.to_string(),
                });
        }
    }
    found.into_values().collect()
}

#[derive(Debug, Clone, Copy)]
struct Operation<'p> {
    work: BlockingWork,
    file: &'p Utf8Path,
    start: LineColumn,
}

#[derive(Debug, Clone, Copy)]
enum Step<'p> {
    Blocks(Operation<'p>),
    Calls(usize),
}

type Code<'p> = BTreeMap<usize, Vec<(Span, Step<'p>)>>;

fn steps<'c, 'p>(
    index: &FunctionIndex<'p>,
    code: &'c mut Code<'p>,
    id: usize,
) -> &'c [(Span, Step<'p>)] {
    code.entry(id)
        .or_insert_with(|| WorkerCode::read(index, &index.functions[id]))
}

#[derive(Default)]
struct Reached<'p> {
    blocking: Vec<Operation<'p>>,
    async_callees: Vec<usize>,
}

fn reached_work<'p>(index: &FunctionIndex<'p>, code: &mut Code<'p>, step: Step<'p>) -> Reached<'p> {
    let mut reached = Reached::default();
    let mut pending = vec![step];
    let mut visited = BTreeSet::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Blocks(operation) => reached.blocking.push(operation),
            Step::Calls(id) if !visited.insert(id) => {}
            Step::Calls(id) if index.functions[id].signature.asyncness.is_some() => {
                reached.async_callees.push(id);
            }
            Step::Calls(id) => {
                let steps = steps(index, code, id).iter().rev();
                pending.extend(steps.map(|(_, step)| *step));
            }
        }
    }
    reached
}

struct WorkerCode<'a, 'p> {
    index: &'a FunctionIndex<'p>,
    function: &'a Function<'p>,
    receivers: LocalValues<Receiver>,
    steps: Vec<(Span, Step<'p>)>,
}

impl<'a, 'p> WorkerCode<'a, 'p> {
    fn read(index: &'a FunctionIndex<'p>, function: &'a Function<'p>) -> Vec<(Span, Step<'p>)> {
        let mut code = Self {
            index,
            function,
            receivers: LocalValues::default(),
            steps: Vec::new(),
        };
        for input in &function.signature.inputs {
            if let FnArg::Typed(input) = input {
                let receiver = code.receiver_type(&input.ty);
                code.receivers.bind(&input.pat, receiver);
            }
        }
        code.visit_block(function.block);
        code.steps
    }

    fn blocks(&mut self, span: Span, work: BlockingWork) {
        let operation = Operation {
            work,
            file: &self.function.file.relative_path,
            start: span.start(),
        };
        self.steps.push((span, Step::Blocks(operation)));
    }

    fn canonical(&self, path: &Path) -> Vec<String> {
        self.index.canonical_path(self.function, path)
    }

    fn receiver_type(&self, ty: &Type) -> Option<Receiver> {
        match ty {
            Type::Reference(reference) => self.receiver_type(&reference.elem),
            Type::Path(ty) if ty.qself.is_none() => Receiver::of_type(&self.canonical(&ty.path)),
            _ => None,
        }
    }

    fn receiver(&self, expr: &Expr) -> Option<Receiver> {
        match ungrouped_expression(expr) {
            Expr::Path(path) => self
                .receivers
                .get(expr)
                .or_else(|| Receiver::of_type(&self.canonical(&path.path))),
            Expr::Reference(reference) => self.receiver(&reference.expr),
            Expr::Try(attempt) => self.receiver(&attempt.expr),
            Expr::MethodCall(call) => self
                .receiver(&call.receiver)
                .filter(|receiver| receiver.keeps(&call.method.to_string())),
            Expr::Call(call) => {
                let Expr::Path(function) = ungrouped_expression(&call.func) else {
                    return None;
                };
                let path = self.canonical(&function.path);
                let (constructor, ty) = path.split_last()?;
                matches!(
                    constructor.as_str(),
                    "new" | "new_with_secret" | "default" | "from"
                )
                .then(|| Receiver::of_type(ty))
                .flatten()
            }
            _ => None,
        }
    }

    fn method_work(&self, call: &ExprMethodCall) -> Option<BlockingWork> {
        let method = call.method.to_string();
        if let Some(receiver) = self.receiver(&call.receiver) {
            return receiver.work(&method);
        }
        let Expr::Reference(hashers) = call.args.first()? else {
            return None;
        };
        let Expr::Array(hashers) = ungrouped_expression(&hashers.expr) else {
            return None;
        };
        (method == "verify_password"
            && hashers
                .elems
                .iter()
                .any(|hasher| self.receiver(hasher) == Some(Receiver::Hasher)))
        .then_some(BlockingWork::PasswordHash)
    }
}

impl<'ast> Visit<'ast> for WorkerCode<'_, '_> {
    visit_production_code!('ast);

    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = self.receivers.clone();
        visit::visit_block(self, block);
        self.receivers = outer;
    }

    fn visit_local(&mut self, local: &'ast Local) {
        visit::visit_local(self, local);
        let receiver = local
            .init
            .as_ref()
            .and_then(|init| self.receiver(&init.expr));
        self.receivers.bind(&local.pat, receiver);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(function) = ungrouped_expression(&call.func) {
            if let Some(id) = self.index.resolve(self.function, &function.path) {
                self.steps.push((call_span(call), Step::Calls(id)));
            } else if let Some(work) = BlockingWork::of_function(&self.canonical(&function.path)) {
                self.blocks(call_span(call), work);
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if let Some(work) = self.method_work(call) {
            self.blocks(call.span(), work);
        } else if matches!(ungrouped_expression(&call.receiver), Expr::Path(path) if path.path.is_ident("self"))
        {
            let method = self.function.owner.as_deref().and_then(|owner| {
                self.index
                    .method(self.function, owner, &call.method.to_string())
            });
            self.steps
                .extend(method.map(|id| (call.span(), Step::Calls(id))));
        }
        self.visit_expr(&call.receiver);
        let runs_inline = runs_closure_inline(&call.method.to_string());
        for arg in &call.args {
            match arg {
                Expr::Closure(closure) if runs_inline => self.visit_expr(&closure.body),
                _ => self.visit_expr(arg),
            }
        }
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        visit_macro_arguments(invocation, |expr| self.visit_expr(expr));
    }
}

fn runs_closure_inline(method: &str) -> bool {
    matches!(
        method,
        "all"
            | "and_then"
            | "any"
            | "filter"
            | "filter_map"
            | "find"
            | "find_map"
            | "flat_map"
            | "for_each"
            | "inspect"
            | "is_ok_and"
            | "is_some_and"
            | "map"
            | "map_err"
            | "map_or"
            | "map_or_else"
            | "ok_or_else"
            | "or_else"
            | "then"
            | "unwrap_or_else"
    )
}
