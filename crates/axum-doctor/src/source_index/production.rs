use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, Token};
use web_doctor_core::rust_rules::TestCode;

use crate::model::{SourceFile, SourceTarget, WorkspaceInfo};

pub(crate) fn production_args<'a>(
    args: &'a Punctuated<Expr, Token![,]>,
    tests: &'a TestCode,
) -> impl Iterator<Item = &'a Expr> {
    args.iter().filter(|arg| !tests.contains(arg.span()))
}

pub(super) fn classify_targets(workspace: &WorkspaceInfo, files: &mut [SourceFile]) {
    let by_path: BTreeMap<_, _> = files
        .iter()
        .map(|file| (file.path.as_path(), file))
        .collect();
    let mut pending = workspace
        .selected()
        .flat_map(|package| &package.targets)
        .filter_map(|target| {
            let file = *by_path.get(target.src_path.as_path())?;
            let kind = if target.kind.iter().any(|kind| kind == "test") {
                SourceTarget::Test
            } else if target.kind.iter().any(|kind| kind.contains("lib")) {
                SourceTarget::Library
            } else {
                SourceTarget::Binary
            };
            Some((file, file.path.parent()?.to_owned(), kind))
        })
        .collect::<Vec<_>>();
    let mut origins = BTreeMap::new();
    let mut tests = BTreeSet::new();
    let mut visited = BTreeSet::new();
    while let Some((file, directory, kind)) = pending.pop() {
        let kind = if file.target == SourceTarget::Test {
            SourceTarget::Test
        } else {
            kind
        };
        if !visited.insert((file.path.as_path(), directory.clone(), kind)) {
            continue;
        }
        if kind == SourceTarget::Test {
            tests.insert((&file.package, &file.relative_path));
        } else {
            let origin = origins.entry(file.path.as_path()).or_insert(kind);
            *origin = (*origin).max(kind);
        }
        let Some(syntax) = file.parsed() else {
            continue;
        };
        let mut modules = ModuleFiles::default();
        modules.visit_file(syntax);
        for (inline_dir, module) in modules.declarations {
            if let Some((child, dir)) =
                resolve_module(&by_path, file, &directory, &inline_dir, module)
            {
                pending.push((
                    child,
                    dir,
                    if file.test_code.contains(module.ident.span()) {
                        SourceTarget::Test
                    } else {
                        kind
                    },
                ));
            }
        }
    }
    let targets: Vec<_> = files
        .iter()
        .map(|file| {
            origins
                .get(file.path.as_path())
                .copied()
                .unwrap_or(file.target)
        })
        .collect();
    for (file, target) in files.iter_mut().zip(targets) {
        file.target = target;
    }
}

#[derive(Default)]
struct ModuleFiles<'ast> {
    inline_dir: Utf8PathBuf,
    declarations: Vec<(Utf8PathBuf, &'ast syn::ItemMod)>,
}

impl<'ast> Visit<'ast> for ModuleFiles<'ast> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if module.content.is_none() {
            self.declarations.push((self.inline_dir.clone(), module));
            return;
        }
        let parent = self.inline_dir.clone();
        self.inline_dir.push(
            module
                .attrs
                .iter()
                .find_map(path_attribute)
                .unwrap_or_else(|| module.ident.unraw().to_string().into()),
        );
        syn::visit::visit_item_mod(self, module);
        self.inline_dir = parent;
    }
}

fn path_attribute(attr: &syn::Attribute) -> Option<Utf8PathBuf> {
    let meta = attr.meta.require_name_value().ok()?;
    let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(path),
        ..
    }) = &meta.value
    else {
        return None;
    };
    meta.path.is_ident("path").then(|| path.value().into())
}

fn resolve_module<'a>(
    files: &BTreeMap<&Utf8Path, &'a SourceFile>,
    file: &SourceFile,
    directory: &Utf8Path,
    inline_dir: &Utf8Path,
    module: &syn::ItemMod,
) -> Option<(&'a SourceFile, Utf8PathBuf)> {
    let mut child = join_module_path(directory, inline_dir);
    if let Some(path) = module.attrs.iter().find_map(path_attribute) {
        let base = if inline_dir.as_str().is_empty() {
            file.path.parent()?
        } else {
            &child
        };
        let child = join_module_path(base, &path);
        return Some((*files.get(child.as_path())?, child.parent()?.to_owned()));
    }
    child.push(module.ident.unraw().to_string());
    let source = files
        .get(child.with_extension("rs").as_path())
        .or_else(|| files.get(child.join("mod.rs").as_path()))?;
    Some((*source, child))
}

fn join_module_path(base: &Utf8Path, path: &Utf8Path) -> Utf8PathBuf {
    let mut joined = base.to_owned();
    for component in path.components() {
        match component {
            Utf8Component::ParentDir => {
                joined.pop();
            }
            Utf8Component::CurDir => {}
            _ => joined.push(component),
        }
    }
    joined
}
