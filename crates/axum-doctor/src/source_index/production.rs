use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use proc_macro2::Span;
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
        let Some(parent) = file.path.parent() else {
            continue;
        };
        let mut modules = ModuleFiles {
            directory: parent.to_owned(),
            implicit_dir: Some(&directory),
            declarations: Vec::new(),
        };
        modules.visit_file(syntax);
        for (path, span) in modules.declarations {
            if let Some((child, dir)) = path.resolve(&by_path) {
                pending.push((
                    child,
                    dir,
                    if file.test_code.contains(span) {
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
                .unwrap_or_else(|| {
                    if tests.contains(&(&file.package, &file.relative_path)) {
                        SourceTarget::Test
                    } else {
                        file.target
                    }
                })
        })
        .collect();
    for (file, target) in files.iter_mut().zip(targets) {
        file.target = target;
    }
}

struct ModuleFiles<'dir> {
    directory: Utf8PathBuf,
    implicit_dir: Option<&'dir Utf8Path>,
    declarations: Vec<(ModulePath, Span)>,
}

impl<'ast> Visit<'ast> for ModuleFiles<'_> {
    fn visit_block(&mut self, block: &'ast syn::Block) {
        let implicit_dir = self.implicit_dir.take();
        syn::visit::visit_block(self, block);
        self.implicit_dir = implicit_dir;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let path = match module.attrs.iter().find_map(path_attribute) {
            Some(path) => ModulePath::Explicit(join_module_path(&self.directory, &path)),
            None => ModulePath::ByName(
                self.implicit_dir
                    .unwrap_or(&self.directory)
                    .join(module.ident.unraw().to_string()),
            ),
        };
        if module.content.is_none() {
            self.declarations.push((path, module.ident.span()));
            return;
        }
        let implicit_dir = self.implicit_dir.take();
        let (ModulePath::Explicit(dir) | ModulePath::ByName(dir)) = path;
        let parent = std::mem::replace(&mut self.directory, dir);
        syn::visit::visit_item_mod(self, module);
        self.directory = parent;
        self.implicit_dir = implicit_dir;
    }
}

enum ModulePath {
    Explicit(Utf8PathBuf),
    ByName(Utf8PathBuf),
}

impl ModulePath {
    fn resolve<'a>(
        self,
        files: &BTreeMap<&Utf8Path, &'a SourceFile>,
    ) -> Option<(&'a SourceFile, Utf8PathBuf)> {
        match self {
            Self::Explicit(path) => Some((*files.get(path.as_path())?, path.parent()?.to_owned())),
            Self::ByName(dir) => {
                let source = files
                    .get(dir.with_extension("rs").as_path())
                    .or_else(|| files.get(dir.join("mod.rs").as_path()))?;
                Some((*source, dir))
            }
        }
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
