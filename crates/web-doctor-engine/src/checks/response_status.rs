//! Upstream responses used without a look at their HTTP status.

mod body_reads;
mod requests;

use std::collections::BTreeMap;

use proc_macro2::{LineColumn, Span};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprMatch, Ident, Pat, Stmt, Token};
use web_doctor_core::rust_rules::TestCode;
use web_doctor_core::{Category, Confidence, Diagnostic, RuleMetadataSpec, Severity, SourceSpan};

use crate::catalog::RuleMetadata;
use crate::context::AnalysisContext;
use crate::identifiers::identifiers;
use crate::model::SourceFile;
use crate::source_index::ungrouped_expression;

use self::body_reads::{reads_body, BodyReads, PayloadTypes};
use self::requests::{bound_name, Bindings};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Upstream response status not checked",
        category: Category::HttpClient,
        severity: Severity::Warn,
        confidence: Confidence::Medium,
        tags: &["http-client", "reqwest"],
        explanation: "Reports `reqwest` responses that are read or treated as a success without checking the HTTP status.",
        remediation: "Call `error_for_status()` on the response, or check `status()` before you use it.",
    }
}

/// Reports responses that the packages the framework [owns](AnalysisContext::owns) use unchecked.
#[must_use]
pub fn check(metadata: &RuleMetadata, context: AnalysisContext<'_>) -> Vec<Diagnostic> {
    let project = context.project();
    let mut payloads = BTreeMap::new();
    context
        .owned_files()
        .filter(|file| {
            project
                .workspace
                .package(&file.package)
                .is_some_and(|package| {
                    package
                        .direct_dependencies
                        .iter()
                        .any(|name| name.starts_with("reqwest"))
                })
        })
        .flat_map(|file| {
            let types = payloads
                .entry(&file.package)
                .or_insert_with(|| PayloadTypes::new(project, &file.package));
            unchecked(file, types, metadata)
        })
        .collect()
}

fn unchecked(file: &SourceFile, types: &PayloadTypes, metadata: &RuleMetadata) -> Vec<Diagnostic> {
    let Some(syntax) = file.parsed() else {
        return Vec::new();
    };
    let mut visitor = ResponseVisitor {
        tests: &file.test_code,
        types,
        reads: None,
        bindings: Bindings::default(),
        findings: BTreeMap::new(),
    };
    visitor.visit_file(syntax);
    visitor
        .findings
        .into_iter()
        .map(|(start, problem)| {
            let (line, column) = (start.line, start.column + 1);
            metadata
                .diagnostic_builder()
                .package(file.package.clone())
                .span(SourceSpan::new(file.relative_path.clone(), line, column))
                .message(problem.message())
                .evidence("response", problem.evidence())
                .help(metadata.remediation)
                .build()
        })
        .collect()
}

enum Problem {
    Read(Ident),
    Dropped,
}

impl Problem {
    fn message(&self) -> String {
        match self {
            Self::Read(method) => format!(
                "`.{method}()` reads this response without a visible check of its HTTP status."
            ),
            Self::Dropped => "A 4xx or 5xx answer to this request counts as a success.".to_owned(),
        }
    }

    fn evidence(&self) -> String {
        match self {
            Self::Read(method) => format!("read with `.{method}()`"),
            Self::Dropped => "dropped".to_owned(),
        }
    }
}

struct ResponseVisitor<'a> {
    tests: &'a TestCode,
    types: &'a PayloadTypes,
    reads: Option<BodyReads<'a>>,
    bindings: Bindings,
    findings: BTreeMap<LineColumn, Problem>,
}

impl<'a> ResponseVisitor<'a> {
    fn function(&mut self, signature: &'a syn::Signature, block: &'a Block) {
        let reads = BodyReads::find(self.types, &signature.output, block);
        let outer = self.reads.replace(reads);
        self.visit_block(block);
        self.reads = outer;
    }

    fn report(&mut self, span: Span, problem: Problem) {
        let harmful = match &problem {
            Problem::Read(method) => self
                .reads
                .as_ref()
                .is_some_and(|reads| reads.accepts_error_page(method)),
            Problem::Dropped => true,
        };
        if harmful && !self.tests.contains(span) {
            self.findings.entry(span.start()).or_insert(problem);
        }
    }

    fn scoped(&mut self, visit: impl FnOnce(&mut Self)) {
        let depth = self.bindings.depth();
        visit(self);
        self.bindings.truncate(depth);
    }

    fn follow(&mut self, span: Span, pat: &Pat, uses: impl FnOnce(&mut Uses<'_>)) {
        let problem = match pat {
            Pat::Wild(_) => Some(Problem::Dropped),
            _ => bound_name(pat).and_then(|name| {
                let mut visitor = Uses::new(name);
                uses(&mut visitor);
                visitor.problem()
            }),
        };
        if let Some(problem) = problem {
            self.report(span, problem);
        }
    }

    fn follow_match(&mut self, node: &ExprMatch) {
        let Some(sent) = self
            .bindings
            .sent(&node.expr)
            .filter(|sent| !sent.unwrapped)
        else {
            return;
        };
        let mut problem = None;
        for arm in &node.arms {
            let Some(pat) = success(&arm.pat) else {
                continue;
            };
            if arm.guard.is_some() {
                return;
            }
            problem = match pat {
                Pat::Wild(_) => Some(Problem::Dropped),
                _ => bound_name(pat).and_then(|name| {
                    let mut uses = Uses::new(name);
                    uses.visit_expr(&arm.body);
                    uses.problem()
                }),
            };
        }
        if let Some(problem) = problem {
            self.report(sent.span, problem);
        }
    }

    fn follow_local(&mut self, local: &syn::Local, rest: &[Stmt]) {
        let Some(init) = &local.init else { return };
        let Some(sent) = self.bindings.sent(&init.expr) else {
            return;
        };
        let pat = if sent.unwrapped {
            Some(&local.pat).filter(|pat| !matches!(pat, Pat::Wild(_)))
        } else {
            success(&local.pat)
        };
        if let Some(pat) = pat {
            self.follow(sent.span, pat, |uses| uses.statements(rest));
        }
    }
}

fn success(pat: &Pat) -> Option<&Pat> {
    match pat {
        Pat::TupleStruct(pat)
            if pat.elems.len() == 1
                && pat
                    .path
                    .segments
                    .last()
                    .is_some_and(|name| name.ident == "Ok" || name.ident == "Some") =>
        {
            let inner = &pat.elems[0];
            Some(success(inner).unwrap_or(inner))
        }
        _ => None,
    }
}

impl<'ast> Visit<'ast> for ResponseVisitor<'ast> {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.function(&function.sig, &function.block);
    }

    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        self.function(&function.sig, &function.block);
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        let outer = std::mem::take(&mut self.bindings);
        visit::visit_item(self, item);
        self.bindings = outer;
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.scoped(|visitor| {
            for (index, statement) in block.stmts.iter().enumerate() {
                visitor.visit_stmt(statement);
                match statement {
                    Stmt::Local(local) if !visitor.tests.contains(local.let_token.span) => {
                        visitor.follow_local(local, &block.stmts[index + 1..]);
                        visitor
                            .bindings
                            .bind(&local.pat, local.init.as_ref().map(|init| &*init.expr));
                    }
                    Stmt::Expr(expr, Some(_)) => {
                        if let Some(sent) =
                            visitor.bindings.sent(expr).filter(|sent| sent.unwrapped)
                        {
                            visitor.report(sent.span, Problem::Dropped);
                        }
                    }
                    _ => {}
                }
            }
        });
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::MethodCall(call) if reads_body(&call.method) && call.args.is_empty() => {
                if let Some(sent) = self
                    .bindings
                    .sent(&call.receiver)
                    .filter(|sent| sent.unwrapped)
                {
                    self.report(sent.span, Problem::Read(call.method.clone()));
                }
            }
            Expr::Match(node) => self.follow_match(node),
            Expr::If(node) => {
                if let Expr::Let(condition) = ungrouped_expression(&node.cond) {
                    if let (Some(sent), Some(pat)) = (
                        self.bindings
                            .sent(&condition.expr)
                            .filter(|sent| !sent.unwrapped),
                        success(&condition.pat),
                    ) {
                        self.follow(sent.span, pat, |uses| uses.visit_block(&node.then_branch));
                    }
                }
            }
            _ => {}
        }
        visit::visit_expr(self, expr);
    }
}

struct Uses<'a> {
    name: &'a Ident,
    read: Option<Ident>,
    used: bool,
    settled: bool,
}

impl<'a> Uses<'a> {
    fn new(name: &'a Ident) -> Self {
        Self {
            name,
            read: None,
            used: false,
            settled: false,
        }
    }

    fn statements(&mut self, statements: &[Stmt]) {
        for statement in statements {
            self.visit_stmt(statement);
            if matches!(statement, Stmt::Local(local) if bound_name(&local.pat) == Some(self.name))
            {
                return;
            }
        }
    }

    fn problem(self) -> Option<Problem> {
        match (self.settled, self.read, self.used) {
            (true, ..) | (false, None, true) => None,
            (false, Some(method), _) => Some(Problem::Read(method)),
            (false, None, false) => Some(Problem::Dropped),
        }
    }

    fn is_response(&self, expr: &Expr) -> bool {
        match ungrouped_expression(expr) {
            Expr::Path(path) => path.path.is_ident(self.name),
            Expr::Reference(node) => self.is_response(&node.expr),
            _ => false,
        }
    }
}

impl<'ast> Visit<'ast> for Uses<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Expr::MethodCall(call) = expr {
            if self.is_response(&call.receiver) {
                self.used = true;
                if reads_body(&call.method) {
                    self.read.get_or_insert_with(|| call.method.clone());
                } else if !["headers", "url", "content_length", "version", "remote_addr"]
                    .iter()
                    .any(|name| call.method == name)
                {
                    self.settled = true;
                }
                for arg in &call.args {
                    self.visit_expr(arg);
                }
                return;
            }
        }
        visit::visit_expr(self, expr);
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        self.settled |= path.path.is_ident(self.name);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        match mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            Ok(args) => {
                for arg in &args {
                    self.visit_expr(arg);
                }
            }
            Err(_) => self.settled |= identifiers(mac.tokens.clone()).contains(self.name),
        }
    }
}
