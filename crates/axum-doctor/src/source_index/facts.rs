use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs;
use std::path::MAIN_SEPARATOR;
use std::rc::Rc;

use camino::{Utf8Path, Utf8PathBuf};
use proc_macro2::Span;
use syn::visit::Visit;
use syn::{AttrStyle, Attribute, ItemFn, UseTree};
use web_doctor_core::rust_rules::{is_test_only, TestCode};

use super::serve_calls::serve_calls;
use super::server_code::server_ranges;
use crate::cache::stable_hash;
use crate::identifiers::production_identifiers;
use crate::model::{
    FileOverlay, FunctionInfo, ItemDeclaration, ModuleDeclaration, ModuleKind, PackageInfo,
    SourceFile, SourceSpan, SourceTarget, UseImport, Visibility,
};
use crate::{DoctorError, DoctorResult};

pub(super) struct ParsedSource {
    pub(super) relative_path: Utf8PathBuf,
    pub(super) text: Rc<str>,
    pub(super) test_only: bool,
    pub(super) test_code: Rc<TestCode>,
    pub(super) syntax: Rc<syn::Result<syn::File>>,
    masked_text: Option<Rc<str>>,
    real_module_path: Vec<String>,
    overlay_version: Option<String>,
    content_hash: String,
}

pub(super) fn read_source(
    package: &PackageInfo,
    workspace_root: &Utf8Path,
    real_path: &Utf8Path,
    overlay: Option<&FileOverlay>,
) -> DoctorResult<ParsedSource> {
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
    let relative_path = real_path.strip_prefix(workspace_root).unwrap_or(real_path);
    #[expect(
        clippy::disallowed_methods,
        reason = "the source index owns the only parse of each file"
    )]
    let syntax = Rc::new(syn::parse_file(&text));
    let real_module_path = file_module_path(
        real_path
            .strip_prefix(&package.package_root)
            .unwrap_or(real_path),
    );
    let (test_only, test_code) = match syntax.as_ref() {
        Ok(file) => (is_test_only(&file.attrs), TestCode::find(file)),
        Err(_) => (false, TestCode::default()),
    };
    let test_code = Rc::new(test_code);
    let masked_text = match test_code.mask(&text) {
        Cow::Borrowed(_) => None,
        Cow::Owned(masked) => Some(Rc::<str>::from(masked)),
    };

    Ok(ParsedSource {
        relative_path: with_forward_slashes(relative_path),
        text: text.into(),
        test_only,
        test_code,
        syntax,
        masked_text,
        real_module_path,
        overlay_version,
        content_hash,
    })
}

impl ParsedSource {
    pub(super) fn view(
        &self,
        package: &PackageInfo,
        path: &Utf8Path,
        target: SourceTarget,
        module_path: Vec<String>,
        view: usize,
        collect_identifiers: bool,
    ) -> SourceFile {
        let mut collector = SourceCollector {
            collect_identifiers,
            test_code: &self.test_code,
            relative_path: self.relative_path.clone(),
            module_path: module_path.clone(),
            facts: SourceFacts::default(),
        };
        let mut ranges = Vec::new();
        let mut calls = Vec::new();
        if let Ok(file) = self.syntax.as_ref() {
            collector.visit_file(file);
            calls = serve_calls(
                file,
                &self.text,
                &module_path,
                &collector.facts.uses,
                &self.test_code,
            );
            ranges = server_ranges(
                file,
                &self.text,
                &module_path,
                &collector.facts.uses,
                &self.test_code,
            );
        }
        let facts = collector.facts;
        SourceFile {
            package: package.name.clone(),
            path: path.to_owned(),
            scanned_path: with_forward_slashes(
                path.strip_prefix(&package.package_root).unwrap_or(path),
            ),
            relative_path: self.relative_path.clone(),
            module_path,
            text: self.text.clone(),
            target,
            view,
            test_code: Rc::clone(&self.test_code),
            masked_text: self.masked_text.clone(),
            syntax: Rc::clone(&self.syntax),
            modules: facts.modules,
            uses: facts.uses,
            functions: facts.functions,
            constants: facts.constants,
            type_names: facts.type_names,
            macro_rules: facts.macro_rules,
            real_module_path: self.real_module_path.clone(),
            diagnostic_scopes: Default::default(),
            server_ranges: ranges,
            serve_calls: calls,
            overlay_version: self.overlay_version.clone(),
            content_hash: self.content_hash.clone(),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SourceFacts {
    modules: Vec<ModuleDeclaration>,
    uses: Vec<UseImport>,
    functions: Vec<FunctionInfo>,
    constants: Vec<ItemDeclaration>,
    type_names: Vec<ItemDeclaration>,
    macro_rules: Vec<(Vec<String>, String)>,
}

struct SourceCollector<'a> {
    collect_identifiers: bool,
    test_code: &'a TestCode,
    relative_path: Utf8PathBuf,
    module_path: Vec<String>,
    facts: SourceFacts,
}

impl SourceCollector<'_> {
    fn declaration(&self, name: &syn::Ident, visibility: &syn::Visibility) -> ItemDeclaration {
        ItemDeclaration {
            name: name.to_string(),
            module_path: self.module_path.clone(),
            visibility: Visibility::new(visibility, &self.module_path),
            test_only: self.test_code.contains(name.span()),
        }
    }
}

impl<'ast> Visit<'ast> for SourceCollector<'_> {
    fn visit_block(&mut self, _: &'ast syn::Block) {}

    fn visit_item(&mut self, item: &'ast syn::Item) {
        let declaration = match item {
            syn::Item::Type(item) => Some((&item.ident, &item.vis)),
            syn::Item::Trait(item) => Some((&item.ident, &item.vis)),
            syn::Item::Enum(item) => Some((&item.ident, &item.vis)),
            syn::Item::Union(item) => Some((&item.ident, &item.vis)),
            syn::Item::Struct(item) if matches!(item.fields, syn::Fields::Named(_)) => {
                Some((&item.ident, &item.vis))
            }
            _ => None,
        };
        if let Some((name, visibility)) = declaration {
            self.facts
                .type_names
                .push(self.declaration(name, visibility));
        }
        syn::visit::visit_item(self, item);
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if !item.mac.path.is_ident("macro_rules") {
            return;
        }
        if let Some(name) = item
            .ident
            .as_ref()
            .filter(|name| !self.test_code.contains(name.span()))
        {
            self.facts
                .macro_rules
                .push((self.module_path.clone(), name.to_string()));
        }
    }

    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        let start = function_start(function);
        let mut identifiers = BTreeSet::new();
        if self.collect_identifiers {
            identifiers = production_identifiers(&function.sig, self.test_code);
            identifiers.extend(production_identifiers(&function.block, self.test_code));
            for attribute in &function.attrs {
                identifiers.extend(production_identifiers(attribute.path(), self.test_code));
            }
        }

        self.facts.functions.push(FunctionInfo {
            name: function.sig.ident.to_string(),
            module_path: self.module_path.clone(),
            is_async: function.sig.asyncness.is_some(),
            range: start.start()..function.block.brace_token.span.close().end(),
            identifiers,
            is_handler: false,
            visibility: Visibility::new(&function.vis, &self.module_path),
            test_only: self.test_code.contains(start),
        });
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.facts
            .constants
            .push(self.declaration(&item.ident, &item.vis));
        syn::visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.facts
            .constants
            .push(self.declaration(&item.ident, &item.vis));
        syn::visit::visit_item_static(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let start = item_prefix(&item.attrs, &item.vis)
            .unwrap_or(item.use_token.span)
            .start();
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
        let start = item_prefix(&module.attrs, &module.vis)
            .or_else(|| module.unsafety.map(|token| token.span))
            .unwrap_or(module.mod_token.span)
            .start();
        self.facts.modules.push(ModuleDeclaration {
            visibility: Visibility::new(&module.vis, &self.module_path),
            test_only: self.test_code.contains(module.ident.span()),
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

        self.module_path.push(module.ident.to_string());
        for item in items {
            self.visit_item(item);
        }
        self.module_path.pop();
    }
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

fn with_forward_slashes(path: &Utf8Path) -> Utf8PathBuf {
    path.as_str().replace(MAIN_SEPARATOR, "/").into()
}

pub(super) fn file_module_path(relative_path: &Utf8Path) -> Vec<String> {
    let Ok(source_path) = relative_path.strip_prefix("src") else {
        return Vec::new();
    };
    if matches!(source_path.as_str(), "lib.rs" | "main.rs") {
        return Vec::new();
    }

    module_segments(source_path)
}

pub(super) fn module_segments(source_path: &Utf8Path) -> Vec<String> {
    let mut segments = source_path.iter().collect::<Vec<_>>();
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

fn item_prefix(attrs: &[Attribute], vis: &syn::Visibility) -> Option<Span> {
    if let Some(attr) = attrs
        .iter()
        .find(|attr| matches!(attr.style, AttrStyle::Outer))
    {
        return Some(attr.pound_token.span);
    }
    match vis {
        syn::Visibility::Public(token) => Some(token.span),
        syn::Visibility::Restricted(vis) => Some(vis.pub_token.span),
        syn::Visibility::Inherited => None,
    }
}

pub(crate) fn function_start(function: &ItemFn) -> Span {
    let sig = &function.sig;
    item_prefix(&function.attrs, &function.vis)
        .or_else(|| sig.constness.map(|token| token.span))
        .or_else(|| sig.asyncness.map(|token| token.span))
        .or_else(|| sig.unsafety.map(|token| token.span))
        .or_else(|| sig.abi.as_ref().map(|abi| abi.extern_token.span))
        .unwrap_or(sig.fn_token.span)
}
