use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use proc_macro2::{Delimiter, Span, TokenTree};
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, Token};
use web_doctor_core::rust_rules::TestCode;

use crate::model::{PackageInfo, SourceFile, SourceTarget, TargetInfo};

use super::facts::{file_module_path, module_segments, ParsedSource};

type Sources = BTreeMap<Utf8PathBuf, Rc<ParsedSource>>;

pub(crate) fn production_args<'a>(
    args: &'a Punctuated<Expr, Token![,]>,
    tests: &'a TestCode,
) -> impl Iterator<Item = &'a Expr> {
    args.iter().filter(|arg| !tests.contains(arg.span()))
}

pub(crate) fn ungrouped_expression(expression: &Expr) -> &Expr {
    match expression {
        Expr::Group(group) => ungrouped_expression(&group.expr),
        Expr::Paren(paren) => ungrouped_expression(&paren.expr),
        _ => expression,
    }
}

pub(crate) fn binding_name(pattern: &syn::Pat) -> Option<&syn::Ident> {
    match pattern {
        syn::Pat::Ident(pattern) => Some(&pattern.ident),
        syn::Pat::Type(pattern) => binding_name(&pattern.pat),
        syn::Pat::Paren(pattern) => binding_name(&pattern.pat),
        _ => None,
    }
}

pub(crate) fn call_span(call: &syn::ExprCall) -> Span {
    let start = call.func.span();
    start.join(call.paren_token.span.close()).unwrap_or(start)
}

pub(super) fn source_views(
    package: &PackageInfo,
    sources: &Sources,
    collect_identifiers: bool,
) -> Vec<SourceFile> {
    let mut walk = ModuleWalk::default();
    for target in &package.targets {
        walk.visit_target(package, target, sources);
    }
    let mut files = Vec::new();
    for (path, source) in sources {
        let views = walk.origins.remove(path).unwrap_or_else(|| {
            if source.test_only || walk.tests.contains(&source.relative_path) {
                BTreeSet::from([(
                    SourceTarget::Test,
                    file_module_path(path.strip_prefix(&package.package_root).unwrap_or(path)),
                )])
            } else {
                walk.inferred_origins(package, path)
            }
        });
        for (view, (target, module)) in views.into_iter().enumerate() {
            files.push(source.view(package, path, target, module, view, collect_identifiers));
        }
    }
    files
}

fn source_target(package: &PackageInfo, target: &TargetInfo) -> SourceTarget {
    if target.kind.iter().any(|kind| kind == "test") {
        SourceTarget::Test
    } else if target.kind.iter().any(|kind| kind.contains("lib")) {
        SourceTarget::Library {
            package: package.name.clone(),
            name: target.name.replace('-', "_"),
        }
    } else {
        SourceTarget::Binary(target.src_path.clone())
    }
}

type Origins = BTreeSet<(SourceTarget, Vec<String>)>;

#[derive(Default)]
struct ModuleWalk<'a> {
    origins: BTreeMap<&'a Utf8PathBuf, Origins>,
    declared: BTreeMap<SourceTarget, BTreeSet<Vec<String>>>,
    tests: BTreeSet<&'a Utf8PathBuf>,
    visited_tests: BTreeSet<(&'a Utf8PathBuf, Utf8PathBuf)>,
}

struct PendingModule<'a> {
    path: &'a Utf8PathBuf,
    directory: Utf8PathBuf,
    module: Vec<String>,
    target: SourceTarget,
    ancestors: Vec<&'a Utf8PathBuf>,
}

impl<'a> ModuleWalk<'a> {
    fn inferred_origins(&self, package: &PackageInfo, path: &Utf8Path) -> Origins {
        for directory in path.ancestors().skip(1) {
            let mut roots = package
                .targets
                .iter()
                .filter(|target| {
                    target.src_path.parent() == Some(directory)
                        && (target.is_binary()
                            || target.kind.iter().any(|kind| kind.contains("lib")))
                })
                .peekable();
            if roots.peek().is_none() {
                continue;
            }
            let relative = path.strip_prefix(directory).unwrap_or(path);
            let module = module_segments(relative.as_str());
            let origins = roots
                .map(|target| source_target(package, target))
                .filter(|target| {
                    !self
                        .declared
                        .get(target)
                        .is_some_and(|names| names.contains(&module))
                })
                .map(|target| (target, module.clone()))
                .collect::<Origins>();
            if !origins.is_empty() {
                return origins;
            }
            break;
        }
        BTreeSet::from([(
            SourceTarget::Detached(package.name.clone()),
            file_module_path(path.strip_prefix(&package.package_root).unwrap_or(path)),
        )])
    }

    fn visit_target(&mut self, package: &PackageInfo, target: &TargetInfo, sources: &'a Sources) {
        let Some((root, _)) = sources.get_key_value(&target.src_path) else {
            return;
        };
        let Some(directory) = root.parent() else {
            return;
        };
        let mut pending = vec![PendingModule {
            path: root,
            directory: directory.to_owned(),
            module: Vec::new(),
            target: source_target(package, target),
            ancestors: Vec::new(),
        }];
        while let Some(PendingModule {
            path,
            directory,
            module,
            mut target,
            mut ancestors,
        }) = pending.pop()
        {
            if ancestors.contains(&path) {
                continue;
            }
            let source = &sources[path];
            if source.test_only {
                target = SourceTarget::Test;
            }
            if target == SourceTarget::Test {
                if !self.visited_tests.insert((path, directory.clone())) {
                    continue;
                }
                self.tests.insert(&source.relative_path);
            } else if !self
                .origins
                .entry(path)
                .or_default()
                .insert((target.clone(), module.clone()))
            {
                continue;
            }
            let (Ok(syntax), Some(parent)) = (source.syntax.as_ref(), path.parent()) else {
                continue;
            };
            let mut modules = ModuleFiles {
                directory: parent.to_owned(),
                implicit_dir: Some(&directory),
                module_path: module,
                declared: self.declared.entry(target.clone()).or_default(),
                declarations: Vec::new(),
            };
            modules.visit_file(syntax);
            ancestors.push(path);
            for (child, span, module) in modules.declarations {
                if let Some((path, directory)) = child.resolve(sources) {
                    let target = if source.test_code.contains(span) {
                        SourceTarget::Test
                    } else {
                        target.clone()
                    };
                    pending.push(PendingModule {
                        path,
                        directory,
                        module,
                        target,
                        ancestors: ancestors.clone(),
                    });
                }
            }
        }
    }
}

struct ModuleFiles<'dir> {
    directory: Utf8PathBuf,
    implicit_dir: Option<&'dir Utf8Path>,
    module_path: Vec<String>,
    declared: &'dir mut BTreeSet<Vec<String>>,
    declarations: Vec<(ModulePath, Span, Vec<String>)>,
}

impl<'ast> Visit<'ast> for ModuleFiles<'_> {
    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if !item
            .mac
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "cfg_if")
        {
            return;
        }
        for token in item.mac.tokens.clone() {
            let TokenTree::Group(branch) = token else {
                continue;
            };
            if branch.delimiter() == Delimiter::Brace {
                if let Ok(items) = syn::parse2::<syn::File>(branch.stream()) {
                    self.visit_file(&items);
                }
            }
        }
    }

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
        self.module_path.push(module.ident.to_string());
        self.declared.insert(self.module_path.clone());
        if module.content.is_none() {
            self.declarations
                .push((path, module.ident.span(), self.module_path.clone()));
        } else {
            let implicit_dir = self.implicit_dir.take();
            let (ModulePath::Explicit(dir) | ModulePath::ByName(dir)) = path;
            let parent = std::mem::replace(&mut self.directory, dir);
            syn::visit::visit_item_mod(self, module);
            self.directory = parent;
            self.implicit_dir = implicit_dir;
        }
        self.module_path.pop();
    }
}

enum ModulePath {
    Explicit(Utf8PathBuf),
    ByName(Utf8PathBuf),
}

impl ModulePath {
    fn resolve(self, files: &Sources) -> Option<(&Utf8PathBuf, Utf8PathBuf)> {
        match self {
            Self::Explicit(path) => {
                Some((files.get_key_value(&path)?.0, path.parent()?.to_owned()))
            }
            Self::ByName(dir) => {
                let (path, _) = files
                    .get_key_value(&dir.with_extension("rs"))
                    .or_else(|| files.get_key_value(&dir.join("mod.rs")))?;
                Some((path, dir))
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
