use std::collections::{BTreeMap, BTreeSet, HashMap};

use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{BinOp, Expr, ExprBinary, ExprCall, ExprMethodCall, Pat, Stmt, Token};
use web_doctor_engine::exits::{ends_process, macro_diverges};
use web_doctor_engine::functions::production_arms;
use web_doctor_engine::resolution::segments;
use web_doctor_engine::visit_production_code;

use super::upload::Source;

/// Returns the operands that the code compares with the size of uploaded fields.
pub(super) fn size_limits(source: Source<'_>) -> Vec<&Expr> {
    let totals = Sizes::read(source, BTreeSet::new()).totals;
    Sizes::read(source, totals).limits
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Empty,
    Content,
    Size,
}

impl Kind {
    fn survives(self, method: &str) -> bool {
        match method {
            "clone" | "context" | "expect" | "map_err" | "ok" | "ok_or" | "ok_or_else"
            | "unwrap" | "unwrap_or_default" | "with_context" => true,
            "as_bytes" | "as_mut" | "as_ref" | "as_slice" | "as_str" | "by_ref" | "bytes"
            | "chunk" | "freeze" | "into_bytes" | "next" | "text" | "to_owned" | "to_string"
            | "to_vec" | "try_next" => self == Self::Content,
            "checked_add" | "into" | "saturating_add" | "try_into" | "unwrap_or" => {
                self == Self::Size
            }
            _ => false,
        }
    }
}

type Values = BTreeMap<String, Option<Kind>>;
type Shadowed = (String, Option<Option<Kind>>);

/// What the code knows on one path. `result` is the kind of the last block or arm.
/// `left` means that the path skips the code after it.
#[derive(Clone, Default)]
struct Path {
    values: Values,
    result: Option<Kind>,
    left: bool,
}

/// The paths that leave the body of a loop or labeled block for the code after it.
struct Breaks {
    depth: usize,
    paths: Vec<Path>,
}

struct Sizes<'ast> {
    path: Path,
    breaks: Vec<Breaks>,
    shadowed: Vec<Shadowed>,
    results: HashMap<*const Expr, Option<Kind>>,
    returns: bool,
    totals: BTreeSet<String>,
    limits: Vec<&'ast Expr>,
}

impl<'ast> Sizes<'ast> {
    fn read(source: Source<'ast>, totals: BTreeSet<String>) -> Self {
        let mut sizes = Self {
            path: Path::default(),
            breaks: Vec::new(),
            shadowed: Vec::new(),
            results: HashMap::new(),
            returns: false,
            totals,
            limits: Vec::new(),
        };
        match source {
            Source::Block(block) => sizes.visit_block(block),
            Source::Expr(expr) => sizes.visit_expr(expr),
        }
        sizes
    }

    fn kind(&self, expr: &Expr) -> Option<Kind> {
        match expr {
            Expr::Path(path) if path.path.is_ident("None") => Some(Kind::Empty),
            Expr::Path(_) | Expr::Field(_) => self.value(&self.path, &place(expr)?),
            Expr::Await(expr) => self.kind(&expr.base),
            Expr::Cast(expr) => self.kind(&expr.expr),
            Expr::Group(expr) => self.kind(&expr.expr),
            Expr::Block(_) | Expr::Closure(_) | Expr::If(_) | Expr::Match(_) => {
                *self.results.get(&std::ptr::from_ref(expr))?
            }
            Expr::Paren(expr) => self.kind(&expr.expr),
            Expr::Reference(expr) => self.kind(&expr.expr),
            Expr::Try(expr) => self.kind(&expr.expr),
            Expr::Unary(expr) => self.kind(&expr.expr),
            Expr::Binary(expr) if matches!(expr.op, BinOp::Add(_) | BinOp::Sub(_)) => {
                let is_size = |side| self.kind(side) == Some(Kind::Size);
                (is_size(&expr.left) || is_size(&expr.right)).then_some(Kind::Size)
            }
            Expr::MethodCall(call) if call.method == "next_field" => Some(Kind::Content),
            Expr::MethodCall(call) => {
                let method = call.method.to_string();
                match (self.kind(&call.receiver)?, method.as_str()) {
                    (Kind::Content, "len" | "read" | "read_buf" | "size") => Some(Kind::Size),
                    (_, "and_then" | "map" | "map_ok") => self.kind(call.args.first()?),
                    (kind, method) => kind.survives(method).then_some(kind),
                }
            }
            Expr::Call(call) => self.call_kind(call),
            _ => None,
        }
    }

    fn value(&self, path: &Path, place: &str) -> Option<Kind> {
        match path.values.get(place) {
            Some(kind) => *kind,
            None => self.totals.contains(place).then_some(Kind::Size),
        }
    }

    /// Runs code that only some paths reach and returns what those paths know afterwards.
    fn branch(&mut self, visit: impl FnOnce(&mut Self)) -> Path {
        let start = self.path.clone();
        self.scoped(visit);
        std::mem::replace(&mut self.path, start)
    }

    fn scoped(&mut self, visit: impl FnOnce(&mut Self)) {
        let depth = self.shadowed.len();
        visit(self);
        let shadowed = self.shadowed.split_off(depth);
        restore(&mut self.path.values, &shadowed);
    }

    /// Runs code that may be skipped.
    fn optional(&mut self, visit: impl FnOnce(&mut Self)) {
        let path = self.branch(visit);
        self.join(vec![self.path.clone(), path]);
    }

    /// Runs code that `break` can leave.
    fn breakable(&mut self, visit: impl FnOnce(&mut Self)) {
        self.breaks.push(Breaks {
            depth: self.shadowed.len(),
            paths: vec![self.path.clone()],
        });
        let end = self.branch(visit);
        if let Some(mut breaks) = self.breaks.pop() {
            breaks.paths.push(end);
            self.join(breaks.paths);
        }
    }

    fn jump(&mut self) {
        for breaks in &mut self.breaks {
            let mut path = self.path.clone();
            restore(&mut path.values, &self.shadowed[breaks.depth..]);
            breaks.paths.push(path);
        }
        self.path.left = true;
    }

    /// Keeps what every path that continues agrees on.
    fn join(&mut self, mut paths: Vec<Path>) {
        paths.retain(|path| !path.left);
        let places = paths
            .iter()
            .flat_map(|path| path.values.keys())
            .collect::<BTreeSet<_>>();
        let values = places.into_iter().filter_map(|place| {
            let kinds = paths.iter().map(|path| self.value(path, place));
            Some((place.clone(), kinds.reduce(agreed)?))
        });
        self.path = Path {
            values: values.collect(),
            result: paths
                .iter()
                .map(|path| path.result)
                .reduce(agreed)
                .flatten(),
            left: paths.is_empty(),
        };
    }

    fn call_kind(&self, call: &ExprCall) -> Option<Kind> {
        let Expr::Path(function) = call.func.as_ref() else {
            return None;
        };
        let path = segments(&function.path);
        let (name, owner) = path.split_last()?;
        let owner = owner.last().map_or("", String::as_str);
        if matches!(owner, "Bytes" | "BytesMut" | "String" | "Vec")
            && matches!(name.as_str(), "default" | "new" | "with_capacity")
        {
            return Some(Kind::Empty);
        }
        let arg = match name.as_str() {
            "timeout" | "timeout_at" => call.args.last(),
            _ => call.args.first(),
        };
        let kind = self.kind(arg?)?;
        match (kind, owner, name.as_str()) {
            (Kind::Content, _, "copy" | "copy_buf") => Some(Kind::Size),
            (_, "", "Ok" | "Some")
            | (_, _, "timeout" | "timeout_at")
            | (_, "Box", "pin")
            | (Kind::Content, _, "from_utf8")
            | (Kind::Content, "Bytes" | "BytesMut" | "String" | "Vec", "from")
            | (Kind::Content, "BufReader" | "Cursor" | "StreamReader", "new")
            | (Kind::Size, "i64" | "u32" | "u64" | "u128" | "usize", "from" | "try_from") => {
                Some(kind)
            }
            _ => None,
        }
    }

    fn bind(&mut self, pat: &Pat, kind: Option<Kind>) {
        let mut names = Names::default();
        names.visit_pat(pat);
        for name in names.0 {
            let outer = self.path.values.insert(name.clone(), kind);
            self.shadowed.push((name, outer));
        }
    }

    fn set(&mut self, expr: &Expr, kind: Option<Kind>) {
        if let Some(place) = place(expr) {
            if kind == Some(Kind::Size) {
                self.totals.insert(place.clone());
            }
            self.path.values.insert(place, kind);
        }
    }

    fn set_borrowed(&mut self, args: &Punctuated<Expr, Token![,]>, kind: Option<Kind>) {
        for arg in args {
            if matches!(arg, Expr::Reference(arg) if arg.mutability.is_some()) {
                self.set(arg, kind);
            }
        }
    }

    fn fill(&mut self, call: &ExprMethodCall) {
        let fills_receiver = matches!(
            call.method.to_string().as_str(),
            "append"
                | "extend"
                | "extend_from_slice"
                | "push"
                | "push_str"
                | "put"
                | "put_slice"
                | "write"
                | "write_all"
        );
        let is_content = |expr: &Expr| self.kind(expr) == Some(Kind::Content);
        let fills_args = matches!(
            call.method.to_string().as_str(),
            "read" | "read_buf" | "read_to_end" | "read_to_string"
        ) && is_content(&call.receiver);
        let reads_receiver = matches!(
            call.method.to_string().as_str(),
            "as_ref" | "clone" | "is_empty" | "is_none" | "is_some" | "len"
        );
        if fills_receiver && call.args.iter().any(is_content) {
            self.set(&call.receiver, Some(Kind::Content));
        } else if !reads_receiver && self.kind(&call.receiver) == Some(Kind::Empty) {
            self.set(&call.receiver, None);
        }
        self.set_borrowed(&call.args, fills_args.then_some(Kind::Content));
    }
}

impl<'ast> Visit<'ast> for Sizes<'ast> {
    visit_production_code!('ast);

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr(&mut self, expr: &'ast Expr) {
        visit::visit_expr(self, expr);
        if matches!(
            expr,
            Expr::Block(_) | Expr::Closure(_) | Expr::If(_) | Expr::Match(_)
        ) {
            self.results.insert(expr, self.path.result);
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.scoped(|sizes| {
            visit::visit_block(sizes, block);
            sizes.path.result = match block.stmts.last() {
                Some(Stmt::Expr(expr, None)) => sizes.kind(expr),
                _ => None,
            };
        });
    }

    fn visit_expr_block(&mut self, expr: &'ast syn::ExprBlock) {
        if expr.label.is_some() {
            self.breakable(|sizes| sizes.visit_block(&expr.block));
            self.path.result = None;
        } else {
            self.visit_block(&expr.block);
        }
    }

    fn visit_expr_if(&mut self, expr: &'ast syn::ExprIf) {
        self.scoped(|sizes| {
            sizes.visit_expr(&expr.cond);
            let accepted = sizes.branch(|sizes| sizes.visit_block(&expr.then_branch));
            if let Some((_, otherwise)) = &expr.else_branch {
                sizes.visit_expr(otherwise);
            } else {
                sizes.path.result = None;
            }
            sizes.join(vec![accepted, sizes.path.clone()]);
        });
    }

    fn visit_expr_while(&mut self, expr: &'ast syn::ExprWhile) {
        self.scoped(|sizes| {
            sizes.visit_expr(&expr.cond);
            sizes.breakable(|sizes| sizes.visit_block(&expr.body));
        });
    }

    fn visit_expr_loop(&mut self, expr: &'ast syn::ExprLoop) {
        self.breakable(|sizes| sizes.visit_block(&expr.body));
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        let outer_returns = std::mem::take(&mut self.returns);
        let mut result = None;
        self.optional(|sizes| {
            visit::visit_expr_closure(sizes, closure);
            result = sizes.kind(&closure.body);
        });
        let returns = std::mem::replace(&mut self.returns, outer_returns);
        self.path.result = result.filter(|_| !returns);
    }

    fn visit_expr_async(&mut self, block: &'ast syn::ExprAsync) {
        self.optional(|sizes| visit::visit_expr_async(sizes, block));
    }

    fn visit_expr_return(&mut self, expr: &'ast syn::ExprReturn) {
        visit::visit_expr_return(self, expr);
        self.returns = true;
        self.path.left = true;
    }

    fn visit_expr_break(&mut self, expr: &'ast syn::ExprBreak) {
        visit::visit_expr_break(self, expr);
        self.jump();
    }

    fn visit_expr_continue(&mut self, _: &'ast syn::ExprContinue) {
        self.jump();
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        self.path.left |= macro_diverges(call);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            if let Some((_, otherwise)) = &init.diverge {
                self.optional(|sizes| sizes.visit_expr(otherwise));
            }
        }
        let starts_total = |name: &syn::Ident| self.totals.contains(&name.to_string());
        let kind = match (
            local.init.as_ref().map(|init| init.expr.as_ref()),
            &local.pat,
        ) {
            (None | Some(Expr::Lit(_)), Pat::Ident(pat)) if starts_total(&pat.ident) => {
                Some(Kind::Size)
            }
            (None, _) => Some(Kind::Empty),
            (Some(init), _) => self.kind(init),
        };
        self.bind(&local.pat, kind);
    }

    fn visit_expr_let(&mut self, expr: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, expr);
        self.bind(&expr.pat, self.kind(&expr.expr));
    }

    fn visit_expr_match(&mut self, expr: &'ast syn::ExprMatch) {
        self.visit_expr(&expr.expr);
        let kind = self.kind(&expr.expr);
        let arms = production_arms(expr).map(|arm| {
            self.branch(|sizes| {
                sizes.bind(&arm.pat, kind);
                sizes.visit_arm(arm);
                sizes.path.result = sizes.kind(&arm.body);
            })
        });
        let arms = arms.collect();
        self.join(arms);
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast syn::ExprForLoop) {
        self.visit_expr(&expr.expr);
        self.breakable(|sizes| {
            sizes.bind(&expr.pat, sizes.kind(&expr.expr));
            sizes.visit_block(&expr.body);
        });
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        self.visit_expr(&call.receiver);
        for arg in &call.args {
            if let Expr::Closure(closure) = arg {
                let kind = self.kind(&call.receiver).filter(|_| {
                    matches!(
                        call.method.to_string().as_str(),
                        "and_then" | "inspect" | "is_some_and" | "map" | "map_ok"
                    )
                });
                for input in &closure.inputs {
                    self.bind(input, kind);
                }
            }
            self.visit_expr(arg);
        }
        self.fill(call);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        visit::visit_expr_call(self, call);
        self.path.left |= ends_process(call);
        if self.call_kind(call).is_none() {
            self.set_borrowed(&call.args, None);
        }
    }

    fn visit_expr_assign(&mut self, expr: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, expr);
        if !matches!(expr.right.as_ref(), Expr::Lit(_)) {
            self.set(&expr.left, self.kind(&expr.right));
        }
    }

    fn visit_expr_binary(&mut self, expr: &'ast ExprBinary) {
        visit::visit_expr_binary(self, expr);
        let is_size = |side| self.kind(side) == Some(Kind::Size);
        match expr.op {
            BinOp::AddAssign(_) if is_size(&expr.right) => self.set(&expr.left, Some(Kind::Size)),
            BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_) => {
                match (is_size(&expr.left), is_size(&expr.right)) {
                    (true, false) => self.limits.push(&expr.right),
                    (false, true) => self.limits.push(&expr.left),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// An empty value holds no data, so the other path decides what a value measures.
fn agreed(left: Option<Kind>, right: Option<Kind>) -> Option<Kind> {
    match (left, right) {
        (Some(Kind::Empty), kind) | (kind, Some(Kind::Empty)) => kind,
        _ => left.filter(|_| left == right),
    }
}

fn restore(values: &mut Values, shadowed: &[Shadowed]) {
    for (name, outer) in shadowed.iter().rev() {
        match outer {
            Some(kind) => values.insert(name.clone(), *kind),
            None => values.remove(name),
        };
    }
}

#[derive(Default)]
struct Names(Vec<String>);

impl<'ast> Visit<'ast> for Names {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.0.push(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }
}

fn place(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
        Expr::Field(field) => {
            let syn::Member::Named(member) = &field.member else {
                return None;
            };
            Some(format!("{}.{member}", place(&field.base)?))
        }
        Expr::Group(expr) => place(&expr.expr),
        Expr::Paren(expr) => place(&expr.expr),
        Expr::Reference(expr) => place(&expr.expr),
        Expr::Unary(expr) => place(&expr.expr),
        _ => None,
    }
}
