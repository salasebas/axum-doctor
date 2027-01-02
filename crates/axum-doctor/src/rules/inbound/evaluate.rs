mod calls;
mod select;

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use proc_macro2::TokenTree;
use syn::parse::discouraged::Speculative;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Block, Expr, FnArg, Local, Macro, Pat, Stmt, Token};
use web_doctor_engine::functions::{
    production_arms, production_statements, Function, FunctionIndex,
};
use web_doctor_engine::resolution::last_segment;
use web_doctor_engine::visit_production_code;

use super::known_calls::describe;
use super::served::ServeCall;
use super::value::{handed_over, Route, Service, Task, Value};

const MAX_CALL_DEPTH: usize = 32;
const MAX_INLINED_CALLS: usize = 10_000;

pub(super) struct Exposed {
    pub(super) services: Vec<Service>,
    pub(super) calls: BTreeMap<usize, BTreeSet<usize>>,
    pub(super) serve_calls: Vec<ServeCall>,
}

pub(super) fn exposed_services(index: &FunctionIndex<'_>) -> Exposed {
    let mut evaluator = Evaluator {
        index,
        calls: BTreeMap::new(),
        serve_calls: Vec::new(),
        suspended: None,
        standalone_results: BTreeMap::new(),
        called: BTreeSet::new(),
        inlined: BTreeSet::new(),
        inlined_calls: 0,
        indirect: BTreeSet::new(),
        unresolved_methods: BTreeMap::new(),
        active: Vec::new(),
        exposed: Vec::new(),
        frame: Frame::new(0, 0, Vec::new()),
    };
    for id in 0..index.functions.len() {
        evaluator.standalone(id);
    }

    let mut services = Vec::new();
    let mut factories = Vec::new();
    for (id, function) in index.functions.iter().enumerate() {
        let Some(value) = evaluator.standalone_results.remove(&id) else {
            continue;
        };
        let name = function.signature.ident.to_string();
        let may_have_caller = (function.exported && function.is_trait_default)
            || evaluator.indirect.contains(&id)
            || evaluator
                .unresolved_methods
                .get(&name)
                .is_some_and(|packages| {
                    let local = packages.contains(function.file.package.as_str());
                    (function.is_trait_default && local)
                        || (function.signature.receiver().is_some() && (local || function.exported))
                });
        let value = if may_have_caller {
            value.unresolved()
        } else {
            value
        };
        collect_services(value, &mut |service| {
            if evaluator.called.contains(&id) {
                if function.exported || evaluator.indirect.contains(&id) {
                    factories.push((id, service));
                }
            } else if may_have_caller || service.handed_over {
                services.push(service);
            } else if function.exported {
                factories.push((id, service));
            }
        });
    }
    let inlined = evaluator.inlined;
    services.extend(
        evaluator
            .exposed
            .into_iter()
            .filter(|(root, _)| !inlined.contains(root))
            .map(|(_, service)| service),
    );
    let mount = |id: usize, route: &Route| {
        let (caller, start) = route.registration;
        (
            index.functions[id].site(),
            index.functions[caller].site(),
            start,
            route.handler.map(|id| index.functions[id].site()),
        )
    };
    let mounted = services
        .iter()
        .chain(factories.iter().map(|(_, service)| service))
        .flat_map(|service| &service.routes)
        .flat_map(|route| route.factories.iter().map(|id| mount(*id, route)))
        .collect::<BTreeSet<_>>();
    for (id, mut service) in factories {
        service
            .routes
            .retain(|route| !mounted.contains(&mount(id, route)));
        if !service.routes.is_empty() {
            services.push(service);
        }
    }
    Exposed {
        services,
        calls: evaluator.calls,
        serve_calls: evaluator.serve_calls,
    }
}

fn collect_services(value: Value, emit: &mut impl FnMut(Service)) {
    match value {
        Value::Service(service) if !service.routes.is_empty() => emit(service),
        Value::Tuple(values) => {
            for value in values {
                collect_services(value, emit);
            }
        }
        _ => {}
    }
}

type Scope = Vec<(String, Value)>;

struct Frame {
    entry_function: usize,
    function: usize,
    scope: Scope,
    returned: Option<Value>,
    diverged: bool,
}

impl Frame {
    const fn new(entry_function: usize, function: usize, scope: Scope) -> Self {
        Self {
            entry_function,
            function,
            scope,
            returned: None,
            diverged: false,
        }
    }
}

struct Evaluator<'p> {
    index: &'p FunctionIndex<'p>,
    calls: BTreeMap<usize, BTreeSet<usize>>,
    serve_calls: Vec<ServeCall>,
    suspended: Option<BTreeSet<Task>>,
    standalone_results: BTreeMap<usize, Value>,
    called: BTreeSet<usize>,
    inlined: BTreeSet<usize>,
    inlined_calls: usize,
    indirect: BTreeSet<usize>,
    unresolved_methods: BTreeMap<String, BTreeSet<&'p str>>,
    active: Vec<usize>,
    exposed: Vec<(usize, Service)>,
    frame: Frame,
}

enum BranchBody<'a> {
    Block(&'a Block),
    Expr(&'a Expr),
    Empty,
}

struct Branch<'a> {
    bindings: Scope,
    body: BranchBody<'a>,
}

impl<'p> Evaluator<'p> {
    fn function(&self) -> &'p Function<'p> {
        &self.index.functions[self.frame.function]
    }

    fn standalone(&mut self, id: usize) -> Value {
        if let Some(value) = self.standalone_results.get(&id) {
            return value.clone();
        }
        let suspended = self.suspended.take();
        let value = self.run(id, id, Vec::new());
        self.suspended = suspended;
        self.standalone_results.insert(id, value.clone());
        value
    }

    fn invoke(&mut self, id: usize, args: Vec<Value>) -> Value {
        let affects_callee = args.iter().any(affects_callee);
        let known = !affects_callee && self.standalone_results.contains_key(&id);
        let exhausted = self.active.contains(&id)
            || self.active.len() > MAX_CALL_DEPTH
            || (affects_callee && self.inlined_calls == MAX_INLINED_CALLS);
        if !known && exhausted {
            self.indirect.insert(id);
            return handed_over(args);
        }
        self.called.insert(id);
        let is_async = self.index.functions[id].signature.asyncness.is_some();
        let mut value = if affects_callee {
            self.inlined.insert(id);
            self.inlined_calls += 1;
            let root = self.frame.entry_function;
            if is_async {
                self.suspend(|evaluator| evaluator.run(id, root, args))
            } else {
                self.run(id, root, args)
            }
        } else {
            let call = BTreeSet::from([self.task(id)]);
            let value = self.standalone(id);
            if is_async {
                self.future(call, value)
            } else {
                self.poll(call);
                value
            }
        };
        value.returned_by(id);
        value
    }

    fn task(&self, callee: usize) -> Task {
        Task::Call {
            caller: self.frame.entry_function,
            callee,
        }
    }

    fn poll(&mut self, tasks: BTreeSet<Task>) {
        if let Some(suspended) = &mut self.suspended {
            suspended.extend(tasks);
            return;
        }
        for task in tasks {
            match task {
                Task::Call { caller, callee } => {
                    self.calls.entry(caller).or_default().insert(callee);
                }
                Task::Serve(call) => self.serve_calls[call].polled = true,
            }
        }
    }

    fn awaited(&mut self, value: Value) -> Value {
        match value {
            Value::Future { runs, output } => {
                self.poll(runs);
                *output
            }
            value => value,
        }
    }

    fn unpolled<T>(&mut self, evaluate: impl FnOnce(&mut Self) -> T) -> (T, BTreeSet<Task>) {
        let outer = self.suspended.replace(BTreeSet::new());
        let value = evaluate(self);
        let tasks = mem::replace(&mut self.suspended, outer).unwrap_or_default();
        (value, tasks)
    }

    fn suspend(&mut self, evaluate: impl FnOnce(&mut Self) -> Value) -> Value {
        let (value, tasks) = self.unpolled(evaluate);
        self.future(tasks, value)
    }

    fn future(&mut self, runs: BTreeSet<Task>, value: Value) -> Value {
        if value.is_unknown() {
            return Value::future(runs, value);
        }
        self.poll(runs);
        value
    }

    fn run(&mut self, id: usize, entry_function: usize, args: Vec<Value>) -> Value {
        let function = &self.index.functions[id];
        let caller = mem::replace(&mut self.frame, Frame::new(entry_function, id, Vec::new()));
        self.active.push(id);
        let mut args = args.into_iter();
        for input in &function.signature.inputs {
            if let FnArg::Typed(input) = input {
                let value = match args.next() {
                    None | Some(Value::Opaque) if is_unix_listener(&input.ty) => {
                        Value::UnixListener
                    }
                    value => value.unwrap_or(Value::Opaque),
                };
                self.bind(&input.pat, value);
            }
        }
        let tail = self.block(function.block);
        self.leave_scope(0);
        self.active.pop();
        let frame = mem::replace(&mut self.frame, caller);
        if frame.diverged {
            frame.returned.unwrap_or(Value::Opaque)
        } else {
            join_return(frame.returned, tail)
        }
    }

    fn block(&mut self, block: &Block) -> Value {
        let depth = self.frame.scope.len();
        let mut value = Value::Opaque;
        let mut statements = production_statements(block).peekable();
        while let Some(statement) = statements.next() {
            match statement {
                Stmt::Local(local) => self.local(local),
                Stmt::Expr(expr, None) if statements.peek().is_none() => {
                    value = self.eval(expr);
                }
                Stmt::Expr(expr, _) => {
                    let value = self.eval(expr);
                    self.discard(value);
                }
                Stmt::Macro(statement) => self.macro_call(&statement.mac),
                Stmt::Item(_) => {}
            }
        }
        self.leave_scope(depth);
        value
    }

    fn local(&mut self, local: &Local) {
        let mut value = Value::Opaque;
        if let Some(init) = &local.init {
            value = self.eval(&init.expr);
            if let Some((_, otherwise)) = &init.diverge {
                self.branches([
                    Branch::empty(),
                    Branch {
                        bindings: Scope::new(),
                        body: BranchBody::Expr(otherwise),
                    },
                ]);
            }
        }
        self.bind(&local.pat, value);
    }

    fn bind(&mut self, pat: &Pat, value: Value) {
        match pat {
            Pat::Ident(pat) => self.frame.scope.push((pat.ident.to_string(), value)),
            Pat::Type(pat) => self.bind(&pat.pat, value),
            Pat::Paren(pat) => self.bind(&pat.pat, value),
            Pat::Wild(_) => self.discard(value),
            Pat::TupleStruct(pat)
                if pat.elems.len() == 1
                    && (pat.path.is_ident("Ok") || pat.path.is_ident("Some")) =>
            {
                self.bind(&pat.elems[0], value);
            }
            Pat::Tuple(pat) => {
                let mut values = match value {
                    Value::Tuple(values) => values.into_iter(),
                    _ => Vec::new().into_iter(),
                };
                for pat in &pat.elems {
                    self.bind(pat, values.next().unwrap_or(Value::Opaque));
                }
            }
            _ => self.visit_pat(pat),
        }
    }

    fn leave_scope(&mut self, depth: usize) {
        let dropped = self
            .frame
            .scope
            .split_off(depth.min(self.frame.scope.len()));
        if !self.frame.diverged {
            for (_, value) in dropped {
                self.discard(value);
            }
        }
    }

    fn discard(&mut self, value: Value) {
        collect_services(value, &mut |service| {
            if service.handed_over {
                self.exposed.push((self.frame.entry_function, service));
            }
        });
    }

    fn expose(&mut self, value: Value) {
        collect_services(value, &mut |service| {
            self.exposed.push((self.frame.entry_function, service));
        });
    }

    fn eval(&mut self, expr: &Expr) -> Value {
        match expr {
            Expr::Path(path) => {
                if let Some(name) = path.path.get_ident() {
                    if let Some(value) = self.variable(&name.to_string()) {
                        return match value {
                            Value::Moved => Value::Opaque,
                            _ if value.holds_service() => mem::replace(value, Value::Moved),
                            _ => value.clone(),
                        };
                    }
                }
                let candidates = self.referenced(&path.path);
                self.indirect.extend(candidates);
                Value::Opaque
            }
            Expr::Call(call) => self.call(call),
            Expr::Struct(value) => self.struct_literal(value),
            Expr::MethodCall(_) => self.method_chain(expr),
            Expr::Paren(expr) => self.eval(&expr.expr),
            Expr::Group(expr) => self.eval(&expr.expr),
            Expr::Try(expr) => self.eval(&expr.expr),
            Expr::Await(expr) => {
                let value = self.eval(&expr.base);
                self.awaited(value)
            }
            Expr::Reference(expr) => match self.peek(&expr.expr).cloned() {
                Some(value) if value.holds_service() => {
                    if expr.mutability.is_some() {
                        self.mutably_borrowed(&expr.expr);
                    }
                    Value::Opaque
                }
                Some(value) => value,
                None => self.eval(&expr.expr),
            },
            Expr::Tuple(tuple) => {
                Value::tuple(tuple.elems.iter().map(|expr| self.eval(expr)).collect())
            }
            Expr::Block(block) => self.block(&block.block),
            Expr::Unsafe(block) => self.block(&block.block),
            Expr::Async(block) => self
                .suspend(|evaluator| evaluator.deferred(|evaluator| evaluator.block(&block.block))),
            Expr::Closure(closure) => {
                let value = self.closure(closure);
                let futures = value.futures();
                self.expose(value.unresolved());
                futures
            }
            Expr::If(branch) => self.if_else(branch),
            Expr::Match(expr) => {
                let value = self.eval(&expr.expr);
                let arms = production_arms(expr)
                    .map(|arm| Branch {
                        bindings: self
                            .bindings(|evaluator| evaluator.bind(&arm.pat, value.clone())),
                        body: BranchBody::Expr(&arm.body),
                    })
                    .collect::<Vec<_>>();
                self.branches(arms)
            }
            Expr::Loop(expr) => self.repeated(Scope::new(), &expr.body),
            Expr::While(expr) => {
                let bindings = self.bindings(|evaluator| evaluator.condition(&expr.cond));
                self.repeated(bindings, &expr.body)
            }
            Expr::ForLoop(expr) => {
                self.visit_expr(&expr.expr);
                let bindings = self.bindings(|evaluator| evaluator.bind(&expr.pat, Value::Opaque));
                self.repeated(bindings, &expr.body)
            }
            Expr::Return(expr) => {
                if let Some(expr) = &expr.expr {
                    let value = self.eval(expr);
                    self.frame.returned = Some(join_return(self.frame.returned.take(), value));
                }
                self.frame.diverged = true;
                Value::Opaque
            }
            Expr::Break(_) | Expr::Continue(_) => {
                syn::visit::visit_expr(self, expr);
                self.frame.diverged = true;
                Value::Opaque
            }
            Expr::Assign(assign) => {
                let value = self.eval(&assign.right);
                let variable = match assign.left.as_ref() {
                    Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
                    _ => None,
                };
                match variable.and_then(|name| self.variable(&name)) {
                    Some(variable) => *variable = value,
                    None => self.expose(value.unresolved()),
                }
                Value::Opaque
            }
            Expr::Macro(expr) if last_segment(&expr.mac.path) == "routes" => {
                self.routes_macro(&expr.mac)
            }
            Expr::Macro(expr) if last_segment(&expr.mac.path) == "pin" => {
                match expr.mac.parse_body::<Expr>() {
                    Ok(future) => self.eval(&future),
                    Err(_) => Value::Opaque,
                }
            }
            Expr::Macro(expr) => {
                self.macro_call(&expr.mac);
                Value::Opaque
            }
            _ => {
                syn::visit::visit_expr(self, expr);
                Value::Opaque
            }
        }
    }

    fn variable(&mut self, name: &str) -> Option<&mut Value> {
        self.frame
            .scope
            .iter_mut()
            .rev()
            .find(|(variable, _)| variable == name)
            .map(|(_, value)| value)
    }

    fn unresolved_method(&mut self, name: String) {
        let package = self.function().file.package.as_str();
        self.unresolved_methods
            .entry(name)
            .or_default()
            .insert(package);
    }

    fn calls_method(&mut self, name: &str) -> BTreeSet<Task> {
        let methods = self
            .index
            .methods_named(name, &self.function().file.package);
        let (suspended, called) = methods
            .into_iter()
            .partition::<Vec<_>, _>(|id| self.index.functions[*id].signature.asyncness.is_some());
        self.poll(called.into_iter().map(|id| self.task(id)).collect());
        suspended.into_iter().map(|id| self.task(id)).collect()
    }

    fn referenced(&self, path: &syn::Path) -> Vec<usize> {
        let caller = self.function();
        match self.index.nested(caller, path) {
            Some(id) => vec![id],
            None => self.index.candidates(caller, path),
        }
    }

    fn indirect_call(&mut self, path: &syn::Path) {
        let candidates = self.referenced(path);
        self.poll(candidates.iter().map(|id| self.task(*id)).collect());
        self.indirect.extend(candidates);
    }

    fn peek(&mut self, expr: &Expr) -> Option<&Value> {
        let Expr::Path(path) = expr else {
            return None;
        };
        let name = path.path.get_ident()?.to_string();
        self.variable(&name).map(|value| &*value)
    }

    fn mutably_borrowed(&mut self, expr: &Expr) {
        let name = describe(expr).unwrap_or_default();
        if let Some(variable) = self.variable(&name) {
            let value = mem::replace(variable, Value::Opaque);
            *variable = value.unresolved();
        }
    }

    fn bindings(&mut self, bind: impl FnOnce(&mut Self)) -> Scope {
        let depth = self.frame.scope.len();
        bind(self);
        self.frame.scope.split_off(depth)
    }

    fn condition(&mut self, condition: &Expr) {
        match condition {
            Expr::Let(condition) => {
                let value = self.eval(&condition.expr);
                self.bind(&condition.pat, value);
            }
            Expr::Binary(chain) if matches!(chain.op, syn::BinOp::And(_)) => {
                self.condition(&chain.left);
                self.condition(&chain.right);
            }
            condition => self.visit_expr(condition),
        }
    }

    fn if_else(&mut self, expr: &syn::ExprIf) -> Value {
        let bindings = self.bindings(|evaluator| evaluator.condition(&expr.cond));
        let otherwise = expr
            .else_branch
            .as_ref()
            .map_or(BranchBody::Empty, |(_, body)| BranchBody::Expr(body));
        self.branches([
            Branch {
                bindings,
                body: BranchBody::Block(&expr.then_branch),
            },
            Branch {
                bindings: Scope::new(),
                body: otherwise,
            },
        ])
    }

    fn branches<'a>(&mut self, branches: impl IntoIterator<Item = Branch<'a>>) -> Value {
        let before = mem::take(&mut self.frame.scope);
        let mut joined: Option<(Scope, Value)> = None;
        for branch in branches {
            self.frame.scope.clone_from(&before);
            self.frame.diverged = false;
            self.frame.scope.extend(branch.bindings);
            let value = match branch.body {
                BranchBody::Block(block) => self.block(block),
                BranchBody::Expr(expr) => self.eval(expr),
                BranchBody::Empty => Value::Opaque,
            };
            self.leave_scope(before.len());
            let scope = mem::take(&mut self.frame.scope);
            if self.frame.diverged {
                continue;
            }
            joined = Some(match joined {
                Some((other, result)) => (join_scopes(other, scope), result.join(value)),
                None => (scope, value),
            });
        }
        self.frame.diverged = joined.is_none();
        let (scope, value) = joined.unwrap_or((before, Value::Opaque));
        self.frame.scope = scope;
        value
    }

    fn repeated(&mut self, bindings: Scope, body: &Block) -> Value {
        self.branches([
            Branch::empty(),
            Branch {
                bindings,
                body: BranchBody::Block(body),
            },
        ])
    }

    fn deferred(&mut self, body: impl FnOnce(&mut Self) -> Value) -> Value {
        let returned = self.frame.returned.take();
        let diverged = mem::replace(&mut self.frame.diverged, false);
        let value = body(self);
        let own = mem::replace(&mut self.frame.returned, returned);
        self.frame.diverged = diverged;
        join_return(own, value)
    }

    fn closure(&mut self, closure: &syn::ExprClosure) -> Value {
        self.deferred(|evaluator| {
            let depth = evaluator.frame.scope.len();
            for input in &closure.inputs {
                evaluator.bind(input, Value::Opaque);
            }
            let value = evaluator.eval(&closure.body);
            evaluator.leave_scope(depth);
            value
        })
    }

    fn macro_call(&mut self, item: &Macro) {
        if matches!(
            last_segment(&item.path).as_str(),
            "bail" | "panic" | "unreachable" | "todo" | "unimplemented"
        ) {
            self.frame.diverged = true;
            return;
        }
        if self.select(item) {
            return;
        }
        let Ok(args) = item.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else {
            self.unparsed_macro(item);
            return;
        };
        let polls = matches!(last_segment(&item.path).as_str(), "join" | "try_join");
        for arg in &args {
            if polls {
                let value = self.eval(arg);
                let value = self.awaited(value);
                self.expose(value.unresolved());
            } else if !matches!(arg, Expr::Path(_)) || item.path.is_ident("vec") {
                self.visit_expr(arg);
            }
        }
    }

    fn unparsed_macro(&mut self, item: &Macro) {
        if let Ok(references) = item.parse_body_with(macro_references) {
            for reference in references {
                let path = match reference {
                    MacroReference::Method(name) => {
                        self.unresolved_method(name);
                        continue;
                    }
                    MacroReference::Path(path) => path,
                };
                if let Some(name) = path.get_ident() {
                    if let Some(variable) = self.variable(&name.to_string()) {
                        let value = mem::replace(variable, Value::Moved);
                        self.expose(value.unresolved());
                        continue;
                    }
                }
                self.indirect_call(&path);
            }
        }
    }
}

enum MacroReference {
    Path(syn::Path),
    Method(String),
}

fn macro_references(input: ParseStream<'_>) -> syn::Result<Vec<MacroReference>> {
    use syn::parse::Parser;

    let mut references = Vec::new();
    while !input.is_empty() {
        let fork = input.fork();
        let member = fork.parse::<Option<Token![.]>>()?.is_some();
        if let Ok(expr) = fork.parse::<syn::ExprPath>() {
            input.advance_to(&fork);
            if member {
                if input.peek(syn::token::Paren) {
                    references.push(MacroReference::Method(last_segment(&expr.path)));
                }
            } else if let Some(qualified) = expr.qself {
                if let syn::Type::Path(mut owner) = *qualified.ty {
                    owner
                        .path
                        .segments
                        .extend(expr.path.segments.into_iter().skip(qualified.position));
                    references.push(MacroReference::Path(owner.path));
                }
            } else {
                references.push(MacroReference::Path(expr.path));
            }
        } else if let TokenTree::Group(group) = input.parse()? {
            references.extend(macro_references.parse2(group.stream())?);
        }
    }
    Ok(references)
}

impl Branch<'_> {
    const fn empty() -> Self {
        Self {
            bindings: Scope::new(),
            body: BranchBody::Empty,
        }
    }
}

impl<'ast> Visit<'ast> for Evaluator<'_> {
    visit_production_code!('ast);

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let value = self.eval(expr);
        self.expose(value.unresolved());
    }

    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.frame
            .scope
            .push((pat.ident.to_string(), Value::Opaque));
    }
}

fn join_return(previous: Option<Value>, value: Value) -> Value {
    match previous {
        Some(previous) => previous.join(value),
        None => value,
    }
}

fn affects_callee(arg: &Value) -> bool {
    match arg {
        Value::Service(_) | Value::MethodRouter(_) | Value::UnixListener | Value::Future { .. } => {
            true
        }
        Value::Tuple(values) => values.iter().any(affects_callee),
        Value::Component(layer) | Value::Builder(layer) => !layer.order.is_empty(),
        Value::Opaque | Value::Moved => false,
    }
}

fn is_unix_listener(ty: &syn::Type) -> bool {
    matches!(ty, syn::Type::Path(ty) if last_segment(&ty.path) == "UnixListener")
}

fn join_scopes(left: Scope, right: Scope) -> Scope {
    left.into_iter()
        .zip(right)
        .map(|((name, left), (_, right))| (name, left.join(right)))
        .collect()
}
