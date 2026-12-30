use proc_macro2::{Group, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{ImplItem, Item, TraitItem};

use crate::model::{DiagnosticScope, SourceFile};

impl SourceFile {
    pub(crate) fn diagnostic_scopes(&self) -> &[DiagnosticScope] {
        self.diagnostic_scopes.get_or_init(|| {
            let mut collector = Collector {
                path: self.real_module_path.clone(),
                scopes: Vec::new(),
            };
            if let Some(file) = self.parsed() {
                collector.visit_file(file);
            }
            collector.scopes
        })
    }
}

struct Collector {
    path: Vec<String>,
    scopes: Vec<DiagnosticScope>,
}

impl Collector {
    fn within(&mut self, name: String, span: Span, visit: impl FnOnce(&mut Self)) {
        self.path.push(name);
        visit(self);
        self.scopes.push(DiagnosticScope {
            range: span.start()..span.end(),
            symbol: self.path.join("-"),
        });
        self.path.pop();
    }
}

impl<'ast> Visit<'ast> for Collector {
    fn visit_item(&mut self, item: &'ast Item) {
        let name = match item {
            Item::Fn(function) => function.sig.ident.to_string(),
            Item::Const(item) => format!("const-{}", item.ident),
            Item::Static(item) => format!("static-{}", item.ident),
            Item::Mod(module) => module.ident.to_string(),
            Item::Trait(item) => format!("trait-{}", item.ident),
            Item::Impl(item) => {
                let ty = type_name(&item.self_ty);
                match &item.trait_ {
                    Some((_, path, _)) => format!("impl-{}-for-{ty}", type_name(path)),
                    None => format!("impl-{ty}"),
                }
            }
            _ => return visit::visit_item(self, item),
        };
        self.within(name, item.span(), |collector| {
            visit::visit_item(collector, item)
        });
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let name = match item {
            ImplItem::Fn(method) => method.sig.ident.to_string(),
            ImplItem::Const(item) => format!("const-{}", item.ident),
            _ => return visit::visit_impl_item(self, item),
        };
        self.within(name, item.span(), |collector| {
            visit::visit_impl_item(collector, item)
        });
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let name = match item {
            TraitItem::Fn(method) => method.sig.ident.to_string(),
            TraitItem::Const(item) => format!("const-{}", item.ident),
            _ => return visit::visit_trait_item(self, item),
        };
        self.within(name, item.span(), |collector| {
            visit::visit_trait_item(collector, item)
        });
    }
}

fn type_name(ty: &impl ToTokens) -> String {
    redact_literals(ty.to_token_stream())
        .to_string()
        .replace(" :: ", "-")
        .replace(':', "-")
}

fn redact_literals(tokens: TokenStream) -> TokenStream {
    tokens
        .into_iter()
        .map(|token| match token {
            TokenTree::Group(group) => {
                Group::new(group.delimiter(), redact_literals(group.stream())).into()
            }
            TokenTree::Literal(_) => quote::format_ident!("_literal").into(),
            other => other,
        })
        .collect()
}
