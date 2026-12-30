use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::LineColumn;
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, ExprPath, Item, Macro, Path, Token, UseRename};
use web_doctor_core::rust_rules::is_test_only;

use crate::identifiers::identifiers;
use crate::model::ProjectSnapshot;

use super::evaluate::{exposed_services, Exposure};
use super::functions::{path_start, FunctionIndex};
use super::known_calls::last_segment;
use super::production_code::visit_production_code;
use super::value::{Coverage, HandlerUse};

pub(super) fn covered_handlers<'p>(
    project: &'p ProjectSnapshot,
    index: &FunctionIndex<'p>,
) -> BTreeSet<(&'p camino::Utf8Path, LineColumn)> {
    let mut blocks = BTreeMap::<_, BTreeMap<LineColumn, usize>>::new();
    for (id, function) in index.functions.iter().enumerate() {
        blocks
            .entry((&function.file.path, function.file.view))
            .or_default()
            .insert(function.block.brace_token.span.open().start(), id);
    }
    let mut references = References::default();
    for file in project.source_index.production_files() {
        let Some(syntax) = file.parsed() else {
            return BTreeSet::new();
        };
        if !is_test_only(&syntax.attrs) {
            let mut visitor = ReferenceVisitor {
                index,
                blocks: blocks.get(&(&file.path, file.view)),
                caller: None,
                references: &mut references,
            };
            visitor.visit_file(syntax);
        }
    }

    let mut escaped = BTreeSet::new();
    for (id, function) in index.functions.iter().enumerate() {
        let name = &function.signature.ident;
        if *name != name.unraw() || references.unknown.contains(&name.to_string()) {
            references.blocked.insert(id);
            escaped.insert(id);
        }
    }
    escaped.extend(references.values.iter().map(|site| site.handler));
    let mut covered = BTreeSet::new();
    for service in exposed_services(index, Exposure::Clients(&escaped)) {
        for route in service.routes {
            let Some(site) = route.handler else { continue };
            references.values.remove(&site);
            if route.coverage == Coverage::Covered {
                covered.insert(index.functions[site.handler].site());
            } else {
                references.blocked.insert(site.handler);
            }
        }
    }
    references
        .blocked
        .extend(references.values.iter().map(|site| site.handler));
    for id in references.blocked {
        covered.remove(&index.functions[id].site());
    }
    covered
}

#[derive(Default)]
struct References {
    values: BTreeSet<HandlerUse>,
    blocked: BTreeSet<usize>,
    unknown: BTreeSet<String>,
}

struct ReferenceVisitor<'a> {
    index: &'a FunctionIndex<'a>,
    blocks: Option<&'a BTreeMap<LineColumn, usize>>,
    caller: Option<usize>,
    references: &'a mut References,
}

impl ReferenceVisitor<'_> {
    fn reference(&mut self, path: &Path, usage: Usage) {
        let name = last_segment(path);
        let plain = name.strip_prefix("r#").unwrap_or(&name);
        if !self.index.defines(plain) && !self.index.defines(&name) {
            return;
        }
        let Some(caller) = self.caller else {
            self.references.unknown.insert(plain.to_owned());
            return;
        };
        let function = &self.index.functions[caller];
        let Some(handler) = self.index.client_target(function, path).local() else {
            self.references.unknown.insert(plain.to_owned());
            return;
        };
        match usage {
            Usage::Call => {
                self.references.blocked.insert(handler);
            }
            Usage::Value => {
                self.references.values.insert(HandlerUse {
                    caller,
                    position: path_start(path),
                    handler,
                });
            }
        }
    }
}

enum Usage {
    Call,
    Value,
}

impl<'ast> Visit<'ast> for ReferenceVisitor<'_> {
    visit_production_code!('ast);

    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Fn(item) => &item.attrs,
            Item::Mod(item) => &item.attrs,
            Item::Impl(item) => &item.attrs,
            Item::Trait(item) => &item.attrs,
            Item::Use(item) => &item.attrs,
            Item::Static(item) => &item.attrs,
            Item::Const(item) => &item.attrs,
            Item::Macro(item) => &item.attrs,
            _ => return,
        };
        if !is_test_only(attrs) {
            let outer = self.caller.take();
            visit::visit_item(self, item);
            self.caller = outer;
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = self.caller;
        if let Some(id) = self
            .blocks
            .and_then(|blocks| blocks.get(&block.brace_token.span.open().start()))
        {
            self.caller = Some(*id);
        }
        visit::visit_block(self, block);
        self.caller = outer;
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(path) = call.func.as_ref() {
            self.reference(&path.path, Usage::Call);
            for arg in &call.args {
                self.visit_expr(arg);
            }
        } else {
            visit::visit_expr_call(self, call);
        }
    }

    fn visit_expr_path(&mut self, expr: &'ast ExprPath) {
        self.reference(&expr.path, Usage::Value);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if last_segment(&mac.path) == "routes" {
            if let Ok(paths) = mac.parse_body_with(Punctuated::<Path, Token![,]>::parse_terminated)
            {
                for path in paths {
                    self.reference(&path, Usage::Value);
                }
                return;
            }
        }
        self.references.unknown.extend(
            identifiers(mac.tokens.clone())
                .into_iter()
                .map(|s| s.unraw().to_string()),
        );
    }

    fn visit_use_rename(&mut self, rename: &'ast UseRename) {
        self.references
            .unknown
            .insert(rename.ident.unraw().to_string());
    }
}
