//! The syntax of a project that the evaluator reads, prepared once.

use std::collections::{BTreeMap, HashMap};

use proc_macro2::{LineColumn, Span};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Block, Expr, Item, Macro, Path, Token, Type};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::{Function, FunctionIndex};
use web_doctor_engine::model::{
    PackageInfo, Project, SourceFile, SourceTarget, UseImport, WorkspaceInfo,
};
use web_doctor_engine::resolution::{last_segment, rooted_segments};
use web_doctor_engine::source_index::imports_of;
use web_doctor_engine::visit_production_code;

use super::calls::{constructor, is_constructor_name, Constructor};
use super::macros::{method_attributes, scope_modules, MethodAttribute};
use super::names::{Name, Names, Place};
use crate::framework::ACTIX_WEB;
use crate::routing::services::Cause;

const MAX_SOURCE_LENGTH: usize = 100;

/// Resolves paths to items of Actix, in the packages that use a supported version of it.
pub(super) struct ActixPaths<'a> {
    workspace: &'a WorkspaceInfo,
    functions: &'a FunctionIndex<'a>,
    names: Names<'a>,
    /// Imports inside the body of a function, by its address.
    block_imports: HashMap<*const Block, Vec<UseImport>>,
}

/// Everything that building the route index reads. Its syntax outlives the index.
pub(crate) struct Sources<'a> {
    pub(super) functions: &'a FunctionIndex<'a>,
    pub(super) paths: ActixPaths<'a>,
    declared: HashMap<String, Vec<usize>>,
    trait_defaults: HashMap<String, Vec<usize>>,
    lists: HashMap<(&'a str, LineColumn), Vec<Expr>>,
    attributes: BTreeMap<usize, Vec<MethodAttribute>>,
}

impl<'a> Sources<'a> {
    pub(crate) fn new(project: &'a Project, functions: &'a FunctionIndex<'a>) -> Self {
        let paths = ActixPaths {
            workspace: &project.workspace,
            functions,
            names: Names::new(project.source_index.production_files()),
            block_imports: functions
                .functions
                .iter()
                .filter_map(|function| {
                    let mut imports = BlockImports {
                        file: function.file,
                        found: Vec::new(),
                    };
                    imports.visit_block(function.block);
                    (!imports.found.is_empty())
                        .then_some((std::ptr::from_ref(function.block), imports.found))
                })
                .collect(),
        };
        let scopes: HashMap<(&SourceTarget, Vec<String>), String> = project
            .source_index
            .production_files()
            .filter(|file| paths.is_supported(&file.package))
            .flat_map(|file| {
                scope_modules(&paths, file)
                    .into_iter()
                    .map(move |(module, prefix)| ((&file.target, module), prefix))
            })
            .collect();
        let mut sources = Self {
            functions,
            paths,
            declared: HashMap::new(),
            trait_defaults: HashMap::new(),
            lists: HashMap::new(),
            attributes: BTreeMap::new(),
        };
        for (id, function) in functions.functions.iter().enumerate() {
            let prefix = scopes
                .get(&(&function.file.target, function.module.clone()))
                .filter(|_| function.owner.is_none());
            let attributes =
                method_attributes(&sources.paths, function, prefix.map(String::as_str));
            if !attributes.is_empty() {
                sources.attributes.insert(id, attributes);
            }
            let name = function.signature.ident.to_string();
            if function.owner.is_none() {
                sources.declared.entry(name).or_default().push(id);
            } else if function.is_trait_default {
                sources.trait_defaults.entry(name).or_default().push(id);
            }
            let mut lists = Lists {
                file: function.file,
                found: &mut sources.lists,
            };
            lists.visit_block(function.block);
        }
        sources
    }

    /// The members of a `vec![..]` or `services![..]`.
    pub(super) fn list(&self, file: &'a SourceFile, call: &Macro) -> Option<&[Expr]> {
        let key = (file.relative_path.as_str(), call.bang_token.span.start());
        self.lists.get(&key).map(Vec::as_slice)
    }

    /// The functions that a path can name, one list for each module that declares some.
    ///
    /// `FunctionIndex` takes the macro of `use actix_web::get` for the function in `service(get)`.
    pub(super) fn declared_functions(
        &self,
        function: &Function<'_>,
        path: &Path,
    ) -> Vec<Vec<usize>> {
        let mut found: Vec<Vec<usize>> = Vec::new();
        let Some(candidates) = self.declared.get(last_segment(path).as_str()) else {
            return found;
        };
        self.paths
            .item(function, path, |place, path| -> Option<()> {
                if let [_] = path {
                    let ids = self.in_module(candidates, place);
                    if !ids.is_empty() && !found.contains(&ids) {
                        found.push(ids);
                    }
                }
                None
            });
        found
    }

    /// The method that `Self::method` takes from a trait, when one trait in scope of the package
    /// has it.
    pub(super) fn inherited_method(&self, function: &Function<'_>, path: &Path) -> Option<usize> {
        let [owner, method] = [0, 1].map(|index| path.segments.get(index));
        if owner?.ident != "Self" || function.is_trait_default {
            return None;
        }
        let methods = self.trait_defaults.get(&method?.ident.to_string())?;
        let mut in_target = methods.iter().copied().filter(|id| {
            let candidate = &self.functions.functions[*id];
            candidate.file.target == function.file.target
        });
        let first = in_target.next()?;
        in_target.next().is_none().then_some(first)
    }

    /// Keeps the methods of the type that the path names, when several types share the name.
    pub(super) fn methods_of_type(
        &self,
        function: &Function<'_>,
        path: &Path,
        candidates: &[usize],
    ) -> Vec<usize> {
        let mut owner = path.clone();
        owner.segments.pop();
        owner.segments.pop_punct();
        let found = self.paths.item(function, &owner, |place, path| {
            let [_] = path else {
                return None;
            };
            let ids = self.in_module(candidates, place);
            (!ids.is_empty()).then_some(ids)
        });
        found.unwrap_or_default()
    }

    fn in_module(&self, candidates: &[usize], place: Place<'_>) -> Vec<usize> {
        candidates
            .iter()
            .copied()
            .filter(|id| {
                let function = &self.functions.functions[*id];
                function.file.target == *place.target && function.module == place.module
            })
            .collect()
    }

    pub(super) fn method_attributes(&self, function: usize) -> &[MethodAttribute] {
        self.attributes.get(&function).map_or(&[], Vec::as_slice)
    }

    pub(super) fn function_name(&self, function: usize) -> String {
        let function = &self.functions.functions[function];
        let mut path = function.module.clone();
        path.extend(function.owner.clone());
        path.push(function.signature.ident.to_string());
        path.join("::")
    }

    pub(super) fn functions_with_attributes(&self) -> impl Iterator<Item = usize> + '_ {
        self.attributes.keys().copied()
    }

    pub(super) fn span(&self, function: usize, span: Span) -> SourceSpan {
        let start = span.start();
        self.functions.functions[function]
            .file
            .span_at(start.line.max(1), start.column + 1)
    }
}

impl ActixPaths<'_> {
    pub(super) fn is_supported(&self, package: &str) -> bool {
        self.workspace
            .package(package)
            .is_some_and(uses_supported_version)
    }

    /// Finds the first meaning of `path` outside the workspace that `accept` takes.
    pub(super) fn external<T>(
        &self,
        function: &Function<'_>,
        path: &Path,
        accept: impl Fn(&[&str]) -> Option<T>,
    ) -> Option<T> {
        if !self.is_supported(&function.file.package) {
            return None;
        }
        self.meanings(function, path)
            .iter()
            .find_map(|path| self.find_external(place_of(function), path, &accept))
    }

    /// The path with the import of its block or module, then as written, because a module can
    /// import a macro and a function with one name.
    fn meanings(&self, function: &Function<'_>, path: &Path) -> Vec<Vec<String>> {
        let written = rooted_segments(path);
        let mut meanings = vec![self.functions.canonical_path(function, path)];
        let block = std::ptr::from_ref(function.block);
        for import in self.block_imports.get(&block).into_iter().flatten() {
            if import.is_glob {
                meanings.push([import.target.as_slice(), &written].concat());
            } else if import.alias == written[0] {
                meanings.push([import.target.as_slice(), &written[1..]].concat());
            }
        }
        meanings.push(written);
        meanings
    }

    /// Finds the first meaning of `path` inside the workspace that `accept` takes.
    pub(super) fn item<T>(
        &self,
        function: &Function<'_>,
        path: &Path,
        mut accept: impl FnMut(Place<'_>, &[String]) -> Option<T>,
    ) -> Option<T> {
        self.meanings(function, path).iter().find_map(|path| {
            self.names
                .find(place_of(function), path, &mut |name| match name {
                    Name::Item(place, path) => accept(place, path),
                    Name::External(_) => None,
                })
        })
    }

    pub(super) fn external_at<T>(
        &self,
        place: Place<'_>,
        path: &Path,
        accept: impl Fn(&[&str]) -> Option<T>,
    ) -> Option<T> {
        self.find_external(place, &rooted_segments(path), accept)
    }

    fn find_external<T>(
        &self,
        place: Place<'_>,
        path: &[String],
        accept: impl Fn(&[&str]) -> Option<T>,
    ) -> Option<T> {
        self.names.find(place, path, &mut |name| match name {
            Name::External(path) => accept(&path.iter().map(String::as_str).collect::<Vec<_>>()),
            Name::Item(..) => None,
        })
    }

    pub(super) fn constructor(&self, function: &Function<'_>, path: &Path) -> Option<Constructor> {
        let can_be_actix = |path: &Vec<String>| {
            let [.., owner, name] = path.as_slice() else {
                return path.iter().any(|name| is_constructor_name("", name));
            };
            is_constructor_name(owner, name)
        };
        if !self.meanings(function, path).iter().any(can_be_actix) {
            return None;
        }
        self.external(function, path, constructor)
    }

    /// Whether a type mentions a builder, a service or `ServiceConfig`.
    pub(super) fn mentions_actix(&self, function: &Function<'_>, ty: &Type) -> bool {
        const TYPES: [&str; 12] = [
            "App",
            "Files",
            "HttpServiceFactory",
            "Redirect",
            "Resource",
            "Route",
            "Scope",
            "ServiceConfig",
            "ServiceFactory",
            "SwaggerUi",
            "UtoipaApp",
            "WebService",
        ];
        let mut mentions = Mentions {
            is_found: false,
            accept: &|path| {
                TYPES.contains(&last_segment(path).as_str()) && self.is_actix_type(function, path)
            },
        };
        mentions.visit_type(ty);
        mentions.is_found
    }

    /// Whether a parameter is `&mut ServiceConfig`.
    pub(super) fn is_config(&self, function: &Function<'_>, ty: &Type) -> bool {
        match ty {
            Type::Reference(reference) => match reference.elem.as_ref() {
                Type::Path(ty) => {
                    last_segment(&ty.path) == "ServiceConfig"
                        && self.is_actix_type(function, &ty.path)
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether a crate of Actix declares the function. None of them registers a service.
    pub(super) fn is_actix_function(&self, function: &Function<'_>, path: &Path) -> bool {
        self.external(function, path, |path| {
            path.first()?.starts_with("actix_").then_some(())
        })
        .is_some()
    }

    fn is_actix_type(&self, function: &Function<'_>, path: &Path) -> bool {
        self.external(function, path, |path| {
            matches!(
                path.first(),
                Some(
                    &("actix_web"
                        | "actix_files"
                        | "actix_service"
                        | "utoipa_actix_web"
                        | "utoipa_swagger_ui")
                )
            )
            .then_some(())
        })
        .is_some()
    }

    /// Why `path` is not a function that the route index can read.
    pub(super) fn cause(&self, function: &Function<'_>, path: &Path) -> Cause {
        let package = self.workspace.package(&function.file.package);
        let dependencies = package.map_or(&[][..], |package| &package.direct_dependencies);
        let is_dependency = |name: &str| {
            dependencies
                .iter()
                .any(|dependency| dependency.replace('-', "_") == name)
        };
        let is_self = path
            .segments
            .first()
            .is_some_and(|name| name.ident == "Self");
        if function.is_trait_default && is_self {
            return Cause::UnknownMethod;
        }
        let names = &self.names;
        let is_generated = self.item(function, path, |place, path| match path {
            [name] => Some(names.may_be_generated(place, name)),
            _ => None,
        });
        if is_generated == Some(true) {
            return Cause::Macro;
        }
        let found = self.external(function, path, |path| {
            let (root, rest) = path.split_first()?;
            match *root {
                "alloc" | "core" | "std" => Some(Cause::Value),
                root if !rest.is_empty() && is_dependency(root) => Some(Cause::OutsideWorkspace),
                _ => None,
            }
        });
        found.unwrap_or(Cause::CustomService)
    }

    pub(super) fn names(&self) -> &Names<'_> {
        &self.names
    }
}

pub(super) fn place_of<'f>(function: &'f Function<'_>) -> Place<'f> {
    Place {
        target: &function.file.target,
        module: &function.module,
    }
}

fn uses_supported_version(package: &PackageInfo) -> bool {
    package.depends_on(ACTIX_WEB)
        && package
            .framework_version(ACTIX_WEB)
            .is_none_or(|version| version.major == 4)
}

/// The text of `syntax` on one line, cut when it is long.
pub(super) fn source_text(syntax: &impl Spanned) -> String {
    let text = syntax.span().source_text().unwrap_or_default();
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(MAX_SOURCE_LENGTH) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line,
    }
}

struct BlockImports<'a> {
    file: &'a SourceFile,
    found: Vec<UseImport>,
}

impl Visit<'_> for BlockImports<'_> {
    visit_production_code!('_);

    fn visit_item(&mut self, item: &Item) {
        if let Item::Use(item) = item {
            self.found
                .extend(imports_of(item, &[], false, self.file.span_at(1, 1)));
        }
    }
}

struct Lists<'a, 'found> {
    file: &'a SourceFile,
    found: &'found mut HashMap<(&'a str, LineColumn), Vec<Expr>>,
}

impl Visit<'_> for Lists<'_, '_> {
    fn visit_item(&mut self, _: &syn::Item) {}

    fn visit_macro(&mut self, call: &Macro) {
        if !matches!(last_segment(&call.path).as_str(), "services" | "vec") {
            return;
        }
        let members = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(call.tokens.clone());
        let Ok(members) = members else {
            return;
        };
        for member in &members {
            self.visit_expr(member);
        }
        let key = (
            self.file.relative_path.as_str(),
            call.bang_token.span.start(),
        );
        self.found.insert(key, members.into_iter().collect());
    }
}

struct Mentions<'s> {
    is_found: bool,
    accept: &'s dyn Fn(&Path) -> bool,
}

impl<'ast> Visit<'ast> for Mentions<'_> {
    fn visit_path(&mut self, path: &'ast Path) {
        if !self.is_found {
            self.is_found = (self.accept)(path);
            visit::visit_path(self, path);
        }
    }
}
