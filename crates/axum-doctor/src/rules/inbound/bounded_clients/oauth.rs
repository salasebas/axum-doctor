use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{Expr, Fields, Ident, Item, ItemImpl, Macro, Stmt, Type};

use super::{confined, identifiers, Client, Function, FunctionIndex, ProjectSnapshot};
use crate::route_index::{candidate_paths, path_segments};

pub(super) fn is_adapter<'p>(
    project: &ProjectSnapshot,
    index: &FunctionIndex<'p>,
    handler: &Function<'p>,
    constructor: &Expr,
) -> bool {
    let Expr::Path(path) = constructor else {
        return false;
    };
    let path = index.canonical_path(handler, &path.path);
    let Some(name) = path.last() else {
        return false;
    };
    let mut methods = index
        .functions
        .iter()
        .filter(|f| f.file.package == handler.file.package && f.owner.as_ref() == Some(name));
    let (Some(method), None) = (methods.next(), methods.next()) else {
        return false;
    };
    if method.signature.ident != "call" || index.defines("request_async") {
        return false;
    }
    let mut qualified = method.module.clone();
    qualified.push(name.clone());
    if !candidate_paths(&handler.module, &path).contains(&qualified) {
        return false;
    }

    let Some(syntax) = method.file.parsed() else {
        return false;
    };
    let mut found_client = false;
    let mut found_trait = false;
    for item in &syntax.items {
        match item {
            Item::Struct(item) if item.ident == name => {
                let Fields::Unnamed(fields) = &item.fields else {
                    return false;
                };
                if found_client
                    || fields.unnamed.len() != 1
                    || item.attrs.iter().any(|a| !a.path().is_ident("doc"))
                {
                    return false;
                }
                let Type::Path(field) = &fields.unnamed[0].ty else {
                    return false;
                };
                found_client = index.canonical_path(method, &field.path) == ["reqwest", "Client"];
            }
            Item::Impl(item) if matches!(item.self_ty.as_ref(), Type::Path(ty) if ty.path.is_ident(name)) =>
            {
                if found_trait {
                    return false;
                }
                let Some((_, trait_path, _)) = &item.trait_ else {
                    return false;
                };
                if index.canonical_path(method, trait_path) != ["oauth2", "AsyncHttpClient"] {
                    return false;
                }
                found_trait = true;
            }
            _ => {}
        }
    }
    if !found_client || !found_trait || !awaits_request(method) {
        return false;
    }
    let mut uses = AdapterUses {
        name,
        implementations: 0,
        indirect: false,
    };
    for file in project
        .source_index
        .production_files()
        .filter(|file| file.package == handler.file.package)
    {
        if let Some(syntax) = file.parsed() {
            uses.visit_file(syntax);
        }
    }
    uses.implementations == 1 && !uses.indirect
}

struct AdapterUses<'a> {
    name: &'a str,
    implementations: usize,
    indirect: bool,
}

impl<'ast> Visit<'ast> for AdapterUses<'_> {
    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        let mut owner = item.self_ty.as_ref();
        while let Type::Paren(paren) = owner {
            owner = &paren.elem;
        }
        if matches!(owner, Type::Path(ty) if ty.path.segments.last().is_some_and(|s| s.ident.unraw() == self.name))
        {
            self.implementations += 1;
        }
        visit::visit_item_impl(self, item);
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        use quote::ToTokens;
        self.indirect |= identifiers(item.ty.to_token_stream())
            .iter()
            .any(|id| id.unraw() == self.name);
    }

    fn visit_use_rename(&mut self, rename: &'ast syn::UseRename) {
        self.indirect |= rename.ident.unraw() == self.name;
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.indirect |= identifiers(mac.tokens.clone())
            .iter()
            .any(|id| id.unraw() == self.name);
    }
}

fn awaits_request(method: &Function<'_>) -> bool {
    let [Stmt::Expr(Expr::Call(pin), None)] = method.block.stmts.as_slice() else {
        return false;
    };
    let Some(Expr::Async(future)) = pin.args.first() else {
        return false;
    };
    matches!(pin.func.as_ref(), Expr::Path(path) if path_segments(&path.path).is_some_and(|p| p == ["Box", "pin"]))
        && pin.args.len() == 1
        && future.capture.is_some()
        && confined(
            &future.block.stmts,
            &Ident::new("self", method.signature.ident.span()),
            Client::AdapterField,
        )
}
