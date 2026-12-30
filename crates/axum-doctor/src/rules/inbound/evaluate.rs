mod calls;

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use proc_macro2::TokenTree;
use syn::parse::discouraged::Speculative;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Block, Expr, FnArg, Local, Macro, Pat, Stmt, Token};

use super::functions::{Function, FunctionIndex};
use super::known_calls::{describe, last_segment};
use super::production_code::{production_arms, production_statements, visit_production_code};
use super::value::{handed_over, Coverage, Route, Service, Value};

const MAX_CALL_DEPTH: usize = 32;
const MAX_INLINED_CALLS: usize = 10_000;

#[derive(Clone, Copy)]
pub(super) enum Exposure<'a> {
    Inbound,
    Clients(&'a BTreeSet<usize>),
}

impl Exposure<'_> {
    fn tracks_clients(self) -> bool {
        matches!(self, Self::Clients(_))
    }
}

pub(super) fn exposed_services(index: &FunctionIndex<'_>, exposure: Exposure<'_>) -> Vec<Service> {
    let mut evaluator = Evaluator {
        index,
        exposure,
        standalone_calls: BTreeMap::new(),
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
    let mut roots = Vec::new();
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
            value.unresolved(&format!("a caller of `{name}`"))
        } else {
            value
        };
        if let Exposure::Clients(escaped) = exposure {
            if !evaluator.called.contains(&id) || may_have_caller || escaped.contains(&id) {
                roots.push(id);
                collect_services(index, exposure, value, &mut |service| {
                    services.push(service)
                });
            }
            continue;
        }
        collect_services(index, exposure, value, &mut |service| {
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
    if exposure.tracks_clients() {
        let mut reachable = BTreeSet::new();
        while let Some(root) = roots.pop() {
            if reachable.insert(root) {
                if let Some(calls) = evaluator.standalone_calls.remove(&root) {
                    roots.extend(calls);
                }
            }
        }
        services.extend(
            evaluator
                .exposed
                .into_iter()
                .filter_map(|(root, service)| reachable.contains(&root).then_some(service)),
        );
        return services;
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
            route
                .handler
                .map(|site| index.functions[site.handler].site()),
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
    services
}

fn collect_services(
    index: &FunctionIndex<'_>,
    exposure: Exposure<'_>,
    value: Value,
    emit: &mut impl FnMut(Service),
) {
    match value {
        Value::Service(service) if !service.routes.is_empty() => emit(service),
        Value::MethodRouter(routes) if exposure.tracks_clients() => {
            if let Some((site, span)) = routes
                .iter()
                .find_map(|route| Some((route.handler?, route.span.clone())))
            {
                emit(Service {
                    package: index.functions[site.caller].file.package.clone(),
                    span,
                    routes,
                    handed_over: false,
                });
            }
        }
        Value::Tuple(values) => {
            for value in values {
                collect_services(index, exposure, value, emit);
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
    exposure: Exposure<'p>,
    standalone_calls: BTreeMap<usize, BTreeSet<usize>>,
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
        let value = self.run(id, id, Vec::new());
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
            let name = self.index.functions[id].signature.ident.to_string();
            let value = self.hand_over(args, &format!("`{name}`"));
            self.indirect.insert(id);
            return value;
        }
        self.called.insert(id);
        let mut value = if affects_callee {
            self.inlined.insert(id);
            self.inlined_calls += 1;
            self.run(id, self.frame.entry_function, args)
        } else {
            if self.exposure.tracks_clients() {
                self.standalone_calls
                    .entry(self.frame.entry_function)
                    .or_default()
                    .insert(id);
            }
            self.standalone(id)
        };
        value.returned_by(id);
        value
    }

    fn run(&mut self, id: usize, entry_function: usize, args: Vec<Value>) -> Value {
        let function = &self.index.functions[id];
        let caller = mem::replace(&mut self.frame, Frame::new(entry_function, id, Vec::new()));
        self.active.push(id);
        let mut args = args.into_iter();
        for input in &function.signature.inputs {
            if let FnArg::Typed(input) = input {
                self.bind(&input.pat, args.next().unwrap_or(Value::Opaque));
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
        collect_services(self.index, self.exposure, value, &mut |service| {
            if service.handed_over {
                self.exposed.push((self.frame.entry_function, service));
            }
        });
    }

    fn expose(&mut self, value: Value) {
        collect_services(self.index, self.exposure, value, &mut |service| {
            self.exposed.push((self.frame.entry_function, service));
        });
    }

    fn hand_over(&mut self, args: Vec<Value>, callee: &str) -> Value {
        if self.exposure.tracks_clients() {
            for arg in args {
                self.expose(arg.unresolved(callee));
            }
            return Value::Opaque;
        }
        handed_over(args, callee)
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
                self.indirect_call(&path.path);
                Value::Opaque
            }
            Expr::Call(call) => self.call(call),
            Expr::MethodCall(_) => self.method_chain(expr),
            Expr::Paren(expr) => self.eval(&expr.expr),
            Expr::Group(expr) => self.eval(&expr.expr),
            Expr::Try(expr) => self.eval(&expr.expr),
            Expr::Await(expr) => self.eval(&expr.base),
            Expr::Reference(expr) => match self.peek(&expr.expr).cloned() {
                Some(value) if value.holds_service() => {
                    if expr.mutability.is_some() {
                        self.mutably_borrowed(&expr.expr);
                    }
                    if self.exposure.tracks_clients() {
                        value
                    } else {
                        Value::Opaque
                    }
                }
                Some(value) => value,
                None => self.eval(&expr.expr),
            },
            Expr::Tuple(tuple) => {
                Value::Tuple(tuple.elems.iter().map(|expr| self.eval(expr)).collect())
            }
            Expr::Block(block) => self.block(&block.block),
            Expr::Unsafe(block) => self.block(&block.block),
            Expr::Async(block) => self.deferred(|evaluator| evaluator.block(&block.block)),
            Expr::Closure(closure) => {
                let value = self.closure(closure);
                self.expose(value.unresolved("a closure"));
                Value::Opaque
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
                    None => self.expose(value.unresolved("an assignment")),
                }
                Value::Opaque
            }
            Expr::Macro(expr) if last_segment(&expr.mac.path) == "routes" => {
                self.routes_macro(&expr.mac)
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

    fn indirect_call(&mut self, path: &syn::Path) {
        let caller = self.function();
        if let Some(id) = self.index.nested(caller, path) {
            self.indirect.insert(id);
        } else {
            self.indirect.extend(self.index.candidates(caller, path));
        }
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
            *variable = value.unresolved(&format!("`&mut {name}`"));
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
        let Ok(args) = item.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else {
            self.unparsed_macro(item);
            return;
        };
        for arg in &args {
            if self.exposure.tracks_clients()
                || !matches!(arg, Expr::Path(_))
                || item.path.is_ident("vec")
            {
                self.visit_expr(arg);
            }
        }
    }

    fn unparsed_macro(&mut self, item: &Macro) {
        let reason = format!("`{}!`", last_segment(&item.path));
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
                        self.expose(value.unresolved(&reason));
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
        self.expose(value.unresolved("code the analyzer does not follow"));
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
        Value::Service(_) | Value::MethodRouter(_) => true,
        Value::Tuple(values) => values.iter().any(affects_callee),
        Value::Component(layer) | Value::Builder(layer) => layer.timeout != Coverage::Missing,
        Value::Opaque | Value::Moved => false,
    }
}

fn join_scopes(left: Scope, right: Scope) -> Scope {
    left.into_iter()
        .zip(right)
        .map(|((name, left), (_, right))| (name, left.join(right)))
        .collect()
}
