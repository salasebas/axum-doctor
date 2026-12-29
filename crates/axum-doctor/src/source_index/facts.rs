use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs;
use std::rc::Rc;

use camino::{Utf8Path, Utf8PathBuf};
use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::UseTree;
use web_doctor_core::rust_rules::{is_test_only, TestCode};

use super::server_code::server_ranges;
use crate::cache::stable_hash;
use crate::model::{
    ConstantInfo, FileOverlay, FunctionInfo, ModuleDeclaration, ModuleKind, PackageInfo,
    SourceFile, SourceSpan, SourceTarget, UseImport, Visibility,
};
use crate::{DoctorError, DoctorResult};

pub(super) fn read_source_views(
    package: &PackageInfo,
    workspace_root: &Utf8Path,
    real_path: &Utf8Path,
    paths: BTreeSet<Utf8PathBuf>,
    overlay: Option<&FileOverlay>,
) -> DoctorResult<Vec<SourceFile>> {
    let text = if let Some(overlay) = overlay {
        overlay.text.clone()
    } else {
        fs::read_to_string(real_path).map_err(|source| DoctorError::Io {
            message: format!("failed to read source file `{real_path}`"),
            source: source.to_string(),
        })?
    };
    let content_hash = stable_hash(&text);
    let overlay_version = overlay.map(|overlay| overlay.version.clone());
    let relative_to_package = |path: &Utf8Path| {
        path.strip_prefix(&package.package_root)
            .unwrap_or(path)
            .to_path_buf()
    };
    let relative_path = real_path.strip_prefix(workspace_root).unwrap_or(real_path);
    #[expect(
        clippy::disallowed_methods,
        reason = "the source index owns the only parse of each file"
    )]
    let syntax = Rc::new(syn::parse_file(&text));
    let (diagnostic_scopes, test_only, test_code) = match syntax.as_ref() {
        Ok(file) => (
            super::scopes::collect(file, &file_module_path(&relative_to_package(real_path))),
            is_test_only(&file.attrs),
            TestCode::find(file),
        ),
        Err(_) => (Vec::new(), false, TestCode::default()),
    };
    let test_code = Rc::new(test_code);
    let masked_text = match test_code.mask(&text) {
        Cow::Borrowed(_) => None,
        Cow::Owned(masked) => Some(Rc::<str>::from(masked)),
    };

    Ok(paths
        .into_iter()
        .map(|path| {
            let scanned_path = relative_to_package(&path);
            let module_path = file_module_path(&scanned_path);
            let (facts, server_ranges) = match syntax.as_ref() {
                Ok(file) => {
                    let mut collector = SourceCollector {
                        text: &text,
                        production_text: masked_text.as_deref().unwrap_or(&text),
                        test_code: &test_code,
                        relative_path: relative_path.to_owned(),
                        module_path: module_path.clone(),
                        inline_dir: Utf8PathBuf::new(),
                        facts: SourceFacts::default(),
                    };
                    collector.visit_file(file);
                    let ranges =
                        server_ranges(file, &module_path, &collector.facts.uses, &test_code);
                    (collector.facts, ranges)
                }
                Err(_) => (SourceFacts::default(), Vec::new()),
            };
            SourceFile {
                package: package.name.clone(),
                path,
                scanned_path,
                relative_path: relative_path.to_path_buf(),
                module_path,
                text: text.clone(),
                target: if test_only {
                    SourceTarget::Test
                } else {
                    SourceTarget::Binary
                },
                test_code: Rc::clone(&test_code),
                masked_text: masked_text.clone(),
                syntax: Rc::clone(&syntax),
                modules: facts.modules,
                uses: facts.uses,
                functions: facts.functions,
                constants: facts.constants,
                diagnostic_scopes: diagnostic_scopes.clone(),
                server_ranges,
                overlay_version: overlay_version.clone(),
                content_hash: content_hash.clone(),
            }
        })
        .collect())
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SourceFacts {
    modules: Vec<ModuleDeclaration>,
    uses: Vec<UseImport>,
    functions: Vec<FunctionInfo>,
    constants: Vec<ConstantInfo>,
}

struct SourceCollector<'a> {
    text: &'a str,
    production_text: &'a str,
    test_code: &'a TestCode,
    relative_path: Utf8PathBuf,
    module_path: Vec<String>,
    inline_dir: Utf8PathBuf,
    facts: SourceFacts,
}

impl SourceCollector<'_> {
    fn push_constant(&mut self, name: &syn::Ident, visibility: &syn::Visibility) {
        self.facts.constants.push(ConstantInfo {
            name: name.to_string(),
            module_path: self.module_path.clone(),
            visibility: Visibility::new(visibility, &self.module_path),
            test_only: self.test_code.contains(name.span()),
        });
    }
}

impl<'ast> Visit<'ast> for SourceCollector<'_> {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        let span = function.span();
        let range = span.start()..span.end();
        let start = range.start.line;
        let end = range.end.line;
        let test_only = self.test_code.contains(span);
        let text = if test_only {
            self.text
        } else {
            self.production_text
        };
        let body = line_range(text, start, end);
        let signature = body
            .split(['{', '\n'])
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();

        self.facts.functions.push(FunctionInfo {
            name: function.sig.ident.to_string(),
            module_path: self.module_path.clone(),
            is_async: function.sig.asyncness.is_some(),
            range,
            body,
            signature,
            is_handler: false,
            visibility: Visibility::new(&function.vis, &self.module_path),
            test_only,
        });
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.push_constant(&item.ident, &item.vis);
        syn::visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.push_constant(&item.ident, &item.vis);
        syn::visit::visit_item_static(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let start = span_start(item.span());
        let span = SourceSpan::new(
            self.relative_path.clone(),
            start.line.max(1),
            start.column + 1,
        );
        let test_only = self.test_code.contains(item.use_token.span);
        let imports = imports_of(item, &self.module_path, test_only, span);
        self.facts.uses.extend(imports);
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let mut module_path = self.module_path.clone();
        module_path.push(module.ident.to_string());
        let start = span_start(module.span());
        let path_override = module.attrs.iter().find_map(path_attribute);
        self.facts.modules.push(ModuleDeclaration {
            visibility: Visibility::new(&module.vis, &self.module_path),
            test_only: self.test_code.contains(module.ident.span()),
            inline_dir: self.inline_dir.clone(),
            path_override: path_override.clone(),
            name: module.ident.to_string(),
            module_path: module_path.clone(),
            kind: if module.content.is_some() {
                ModuleKind::Inline
            } else {
                ModuleKind::FileBacked
            },
            span: SourceSpan::new(
                self.relative_path.clone(),
                start.line.max(1),
                start.column + 1,
            ),
        });

        let Some((_, items)) = &module.content else {
            return;
        };

        let parent_dir = self.inline_dir.clone();
        self.inline_dir
            .push(path_override.unwrap_or_else(|| module.ident.unraw().to_string().into()));
        self.module_path.push(module.ident.to_string());
        for item in items {
            self.visit_item(item);
        }
        self.module_path.pop();
        self.inline_dir = parent_dir;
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

pub(crate) fn imports_of(
    item: &syn::ItemUse,
    module_path: &[String],
    test_only: bool,
    span: SourceSpan,
) -> Vec<UseImport> {
    let mut imports = Vec::new();
    collect_use_tree(
        &item.tree,
        &mut Vec::new(),
        module_path,
        &Visibility::new(&item.vis, module_path),
        test_only,
        span,
        &mut imports,
    );
    for import in &mut imports {
        import.is_absolute = item.leading_colon.is_some();
    }
    imports
}

fn collect_use_tree(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    module_path: &[String],
    visibility: &Visibility,
    test_only: bool,
    span: SourceSpan,
    uses: &mut Vec<UseImport>,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_use_tree(
                &path.tree,
                prefix,
                module_path,
                visibility,
                test_only,
                span,
                uses,
            );
            prefix.pop();
        }
        UseTree::Name(name) => {
            let target = import_target(prefix, &name.ident);
            let Some(alias) = target.last().cloned() else {
                return;
            };
            uses.push(UseImport {
                module_path: module_path.to_vec(),
                alias,
                target,
                is_public: *visibility == Visibility::Public,
                visibility: visibility.clone(),
                is_absolute: false,
                is_glob: false,
                test_only,
                type_only: name.ident == "self",
                span,
            });
        }
        UseTree::Rename(rename) => {
            let target = import_target(prefix, &rename.ident);
            uses.push(UseImport {
                module_path: module_path.to_vec(),
                alias: rename.rename.to_string(),
                target,
                is_public: *visibility == Visibility::Public,
                visibility: visibility.clone(),
                is_absolute: false,
                is_glob: false,
                test_only,
                type_only: rename.ident == "self",
                span,
            });
        }
        UseTree::Glob(_) => {
            uses.push(UseImport {
                module_path: module_path.to_vec(),
                alias: "*".to_string(),
                target: prefix.clone(),
                is_public: *visibility == Visibility::Public,
                visibility: visibility.clone(),
                is_absolute: false,
                is_glob: true,
                test_only,
                type_only: false,
                span,
            });
        }
        UseTree::Group(group) => {
            for tree in &group.items {
                collect_use_tree(
                    tree,
                    prefix,
                    module_path,
                    visibility,
                    test_only,
                    span.clone(),
                    uses,
                );
            }
        }
    }
}

fn import_target(prefix: &[String], name: &syn::Ident) -> Vec<String> {
    let mut target = prefix.to_vec();
    if name != "self" {
        target.push(name.to_string());
    }
    target
}

fn file_module_path(relative_path: &Utf8Path) -> Vec<String> {
    let Some(source_path) = relative_path.as_str().strip_prefix("src/") else {
        return Vec::new();
    };
    if matches!(source_path, "lib.rs" | "main.rs") {
        return Vec::new();
    }

    let mut segments = source_path.split('/').collect::<Vec<_>>();
    if segments.last() == Some(&"mod.rs") {
        segments.pop();
    } else {
        let Some(last) = segments.last_mut() else {
            return Vec::new();
        };
        let Some(stem) = last.strip_suffix(".rs") else {
            return Vec::new();
        };
        *last = stem;
    }

    segments
        .into_iter()
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect()
}

fn span_start(span: Span) -> proc_macro2::LineColumn {
    span.start()
}

fn line_range(text: &str, start: usize, end: usize) -> String {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let line_number = index + 1;
            (line_number >= start && line_number <= end).then_some(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
