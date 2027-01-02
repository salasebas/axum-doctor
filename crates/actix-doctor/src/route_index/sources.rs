use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use proc_macro2::{LineColumn, Span};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, Macro, Path, Token, Type};
use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::{Function, FunctionIndex};
use web_doctor_engine::model::{PackageInfo, Project, SourceFile, WorkspaceInfo};
use web_doctor_engine::resolution::rooted_segments;

use super::calls::{constructor, Constructor};
use super::macros::{method_attributes, scope_prefixes, MethodAttribute};
use super::models::{macro_model, MacroArguments, MacroModel};
use super::names::{path_start, ItemKind, Meanings, Name, Names, Namespace, ScopeId};
use super::types::{self, Constant, TypeKey, Types};
use crate::framework::ACTIX_WEB;
use crate::routing::services::Cause;

const MAX_SOURCE_LENGTH: usize = 100;

pub(crate) struct Sources<'a> {
    pub(super) functions: &'a FunctionIndex<'a>,
    workspace: &'a WorkspaceInfo,
    names: Names<'a>,
    types: Types<'a>,
    lists: HashMap<(&'a str, LineColumn), Vec<Expr>>,
    arguments: HashMap<(&'a str, LineColumn), MacroArguments>,
    attributes: BTreeMap<usize, Vec<MethodAttribute>>,
    first_at_site: Vec<usize>,
}

impl<'a> Sources<'a> {
    pub(crate) fn new(project: &'a Project, functions: &'a FunctionIndex<'a>) -> Self {
        let files = || project.source_index.production_files();
        let (names, ids) = Names::new(files(), &functions.functions, &project.workspace);
        let types = Types::new(&names, &ids, &functions.functions);
        let mut sources = Self {
            functions,
            workspace: &project.workspace,
            names,
            types,
            lists: HashMap::new(),
            arguments: HashMap::new(),
            attributes: BTreeMap::new(),
            first_at_site: first_at_site(&functions.functions),
        };
        let prefixes: HashMap<usize, String> = files()
            .filter(|file| sources.is_supported(&file.package))
            .flat_map(|file| scope_prefixes(&sources, file, &ids))
            .collect();
        for (id, function) in functions.functions.iter().enumerate() {
            let prefix = prefixes.get(&id).map_or("", String::as_str);
            let attributes = method_attributes(&sources, function, prefix);
            if !attributes.is_empty() {
                sources.attributes.insert(id, attributes);
            }
            let mut lists = Lists {
                file: function.file,
                found: &mut sources.lists,
                arguments: &mut sources.arguments,
            };
            lists.visit_block(function.block);
        }
        sources
    }

    pub(super) fn list(&self, file: &'a SourceFile, call: &Macro) -> Option<&[Expr]> {
        let key = (file.relative_path.as_str(), call.bang_token.span.start());
        self.lists.get(&key).map(Vec::as_slice)
    }

    pub(super) fn arguments(&self, file: &'a SourceFile, call: &Macro) -> Option<&MacroArguments> {
        let key = (file.relative_path.as_str(), call.bang_token.span.start());
        self.arguments.get(&key)
    }

    pub(super) fn first_at_site(&self, function: usize) -> usize {
        self.first_at_site[function]
    }

    pub(super) fn is_supported(&self, package: &str) -> bool {
        self.workspace
            .package(package)
            .is_some_and(uses_supported_version)
    }

    fn scope_of(&self, function: &Function<'_>, position: LineColumn) -> Option<ScopeId> {
        self.names
            .scope_at(function.file, &function.module, position)
    }

    fn meanings(&self, function: &Function<'_>, path: &Path, namespace: Namespace) -> Rc<Meanings> {
        self.scope_of(function, path_start(path))
            .map(|scope| self.names.resolve(scope, &rooted_segments(path), namespace))
            .unwrap_or_default()
    }

    pub(super) fn resolve(&self, caller: usize, path: &Path) -> Result<Vec<usize>, Cause> {
        let function = &self.functions.functions[caller];
        let mut found: Vec<usize> = Vec::new();
        let mut is_outside = false;
        if let Some(name) = name_in_self(path) {
            if let Some(owner) = self.types.owner(caller) {
                found = self.types.functions(&self.names, owner, &name);
            }
        } else {
            let meanings = self.meanings(function, path, Namespace::Value);
            for name in &meanings.names {
                match name {
                    Name::Item(scope, path) => {
                        for function in self.functions_at(*scope, path) {
                            if !found.contains(&function) {
                                found.push(function);
                            }
                        }
                    }
                    Name::External(_) => is_outside = true,
                    Name::PossiblyExternal(_) => {}
                }
            }
        }
        let Some(&first) = found.first() else {
            return Err(self.cause(caller, path));
        };
        let place = |id: usize| {
            let function = &self.functions.functions[id];
            (&function.file.target, &function.module)
        };
        if is_outside || found.iter().any(|id| place(*id) != place(first)) {
            return Err(Cause::SeveralFunctions);
        }
        Ok(found)
    }

    fn functions_at(&self, scope: ScopeId, path: &[String]) -> Vec<usize> {
        match path {
            [name] => {
                let items = self.names.scope(scope).items(name);
                items
                    .filter_map(|item| match item {
                        ItemKind::Function(id) => Some(id),
                        _ => None,
                    })
                    .collect()
            }
            [owner, name] => {
                let owner = TypeKey::Item(scope, owner.clone());
                self.types.functions(&self.names, &owner, name)
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn methods(&self, ty: &TypeKey, name: &str) -> Vec<usize> {
        self.types.functions(&self.names, ty, name)
    }

    pub(super) fn extension_methods(&self, ty: &str, name: &str) -> Vec<usize> {
        self.types.functions_of_external(ty, name)
    }

    pub(super) fn owner(&self, function: usize) -> Option<Rc<TypeKey>> {
        self.types.owner(function).cloned()
    }

    pub(super) fn type_of(&self, function: usize, ty: &Type) -> Option<Rc<TypeKey>> {
        let syntax = &self.functions.functions[function];
        let scope = self.scope_of(syntax, ty.span().start())?;
        types::written(&self.names, scope, self.types.owner(function), ty)
    }

    pub(super) fn returned_type(&self, function: usize) -> Option<Rc<TypeKey>> {
        let ty = types::returned(&self.functions.functions[function])?;
        self.type_of(function, ty)
    }

    pub(super) fn field_type(&self, ty: &TypeKey, member: &syn::Member) -> Option<Rc<TypeKey>> {
        types::field_type(&self.names, ty, member)
    }

    pub(super) fn type_of_path(&self, function: usize, path: &Path) -> Option<Rc<TypeKey>> {
        let syntax = &self.functions.functions[function];
        let scope = self.scope_of(syntax, path_start(path))?;
        let segments = rooted_segments(path);
        if segments == ["Self"] {
            return self.owner(function);
        }
        let meanings = self.names.resolve(scope, &segments, Namespace::Value);
        let [Name::Item(scope, item)] = meanings.names.as_slice() else {
            return None;
        };
        match item.as_slice() {
            [name] => {
                let items = self.names.scope(*scope).items(name);
                types::only(items.map(|item| match item {
                    ItemKind::Struct(_) => Some(Rc::new(TypeKey::Item(*scope, name.clone()))),
                    ItemKind::Constant { ty, .. } => types::written(&self.names, *scope, None, ty),
                    _ => None,
                }))
            }
            [owner, _] => Some(Rc::new(TypeKey::Item(*scope, owner.clone()))),
            _ => None,
        }
    }

    pub(super) fn type_named(&self, function: usize, path: &Path) -> Option<Rc<TypeKey>> {
        let segments = rooted_segments(path);
        if segments == ["Self"] {
            return self.owner(function);
        }
        let scope = self.scope_of(&self.functions.functions[function], path_start(path))?;
        types::named(&self.names, scope, &segments)
    }

    pub(super) fn constants(&self, scope: ScopeId, path: &[String]) -> Vec<Constant<'a>> {
        let meanings = self.names.resolve(scope, path, Namespace::Value);
        let mut found = Vec::new();
        for name in &meanings.names {
            match name {
                Name::Item(scope, path) => match path.as_slice() {
                    [name] => {
                        let items = self.names.scope(*scope).items(name);
                        found.extend(items.filter_map(|item| match item {
                            ItemKind::Constant { value, .. } => Some((*scope, value)),
                            _ => None,
                        }));
                    }
                    [owner, name] => {
                        let owner = TypeKey::Item(*scope, owner.clone());
                        found.extend(self.types.constants(&owner, name));
                    }
                    _ => {}
                },
                Name::External(_) => return Vec::new(),
                Name::PossiblyExternal(_) => {}
            }
        }
        found
    }

    pub(super) fn constants_in(&self, function: usize, path: &Path) -> Vec<Constant<'a>> {
        if let (Some(name), Some(owner)) = (name_in_self(path), self.types.owner(function)) {
            return self.types.constants(owner, &name).to_vec();
        }
        let syntax = &self.functions.functions[function];
        self.scope_of(syntax, path_start(path))
            .map(|scope| self.constants(scope, &rooted_segments(path)))
            .unwrap_or_default()
    }

    pub(super) fn external<T: PartialEq>(
        &self,
        function: &Function<'_>,
        path: &Path,
        namespace: Namespace,
        accept: impl Fn(&[&str]) -> Option<T>,
    ) -> Option<T> {
        self.is_supported(&function.file.package)
            .then(|| external_in(&self.meanings(function, path, namespace), accept))?
    }

    pub(super) fn external_in_module<T: PartialEq>(
        &self,
        file: &SourceFile,
        module: &[String],
        path: &Path,
        accept: impl Fn(&[&str]) -> Option<T>,
    ) -> Option<T> {
        let scope = self.names.scope_at(file, module, path_start(path))?;
        let meanings = self
            .names
            .resolve(scope, &rooted_segments(path), Namespace::Macro);
        external_in(&meanings, accept)
    }

    pub(super) fn constructor(&self, function: &Function<'_>, path: &Path) -> Option<Constructor> {
        self.external(function, path, Namespace::Value, constructor)
    }

    pub(super) fn possible_constructor(
        &self,
        function: &Function<'_>,
        path: &Path,
    ) -> Option<Constructor> {
        let constructor = match rooted_segments(path).as_slice() {
            [.., owner, name] if owner == "App" && (name == "new" || name == "default") => {
                Constructor::App
            }
            [.., owner, name] if owner == "HttpServer" && name == "new" => Constructor::Server,
            _ => return None,
        };
        let is_possible = self.is_supported(&function.file.package)
            && self.meanings(function, path, Namespace::Value).is_cut_short;
        is_possible.then_some(constructor)
    }

    pub(super) fn creates_app(&self, function: &Function<'_>, path: &Path) -> bool {
        let constructor = self.constructor(function, path);
        matches!(
            constructor.or_else(|| self.possible_constructor(function, path)),
            Some(Constructor::App | Constructor::Server)
        )
    }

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
            accept: &|path| self.is_actix_type(function, path, &TYPES),
        };
        mentions.visit_type(ty);
        mentions.is_found
    }

    pub(super) fn is_config(&self, function: &Function<'_>, ty: &Type) -> bool {
        match ty {
            Type::Reference(reference) => match reference.elem.as_ref() {
                Type::Path(ty) => self.is_actix_type(function, &ty.path, &["ServiceConfig"]),
                _ => false,
            },
            _ => false,
        }
    }

    pub(super) fn is_actix_function(&self, function: &Function<'_>, path: &Path) -> bool {
        let accept = |path: &[&str]| path.first()?.starts_with("actix_").then_some(());
        self.external(function, path, Namespace::Value, accept)
            .is_some()
    }

    fn is_actix_type(&self, function: &Function<'_>, path: &Path, names: &[&str]) -> bool {
        let accept = |path: &[&str]| {
            let is_actix = matches!(
                path.first(),
                Some(
                    &("actix_web"
                        | "actix_files"
                        | "actix_service"
                        | "utoipa_actix_web"
                        | "utoipa_swagger_ui")
                )
            );
            (is_actix && names.contains(path.last()?)).then_some(())
        };
        self.external(function, path, Namespace::Type, accept)
            .is_some()
    }

    fn cause(&self, caller: usize, path: &Path) -> Cause {
        let function = &self.functions.functions[caller];
        let package = self.workspace.package(&function.file.package);
        let dependencies = package.map_or(&[][..], |package| &package.direct_dependencies);
        let is_dependency = |name: &str| {
            dependencies
                .iter()
                .any(|dependency| dependency.replace('-', "_") == name)
        };
        if function.is_trait_default && name_in_self(path).is_some() {
            return Cause::UnknownMethod;
        }
        let meanings = self.meanings(function, path, Namespace::Value);
        if meanings.is_cut_short {
            return Cause::TooLarge;
        }
        if meanings.may_be_generated {
            return Cause::Macro;
        }
        let external = meanings.names.iter().filter_map(Name::external);
        let mut causes = external.filter_map(|path| {
            let (root, rest) = path.split_first()?;
            match root.as_str() {
                "alloc" | "core" | "std" => Some(Cause::Value),
                root if !rest.is_empty() && is_dependency(root) => Some(Cause::OutsideWorkspace),
                _ => None,
            }
        });
        causes.next().unwrap_or(Cause::CustomService)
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

fn first_at_site(functions: &[Function<'_>]) -> Vec<usize> {
    let mut first = HashMap::new();
    let ids = functions.iter().enumerate();
    ids.map(|(id, function)| *first.entry(function.site()).or_insert(id))
        .collect()
}

fn name_in_self(path: &Path) -> Option<String> {
    let mut segments = path.segments.iter();
    let [owner, name] = [segments.next()?, segments.next()?];
    (owner.ident == "Self" && segments.next().is_none()).then(|| name.ident.to_string())
}

fn external_in<T: PartialEq>(
    meanings: &Meanings,
    accept: impl Fn(&[&str]) -> Option<T>,
) -> Option<T> {
    let mut accepted = None;
    for name in &meanings.names {
        let found = name.external().and_then(|path| {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            accept(&path)
        });
        match (name, found) {
            (Name::PossiblyExternal(_), None) => {}
            (_, None) => return None,
            (_, found) if accepted.is_some() && accepted != found => return None,
            (_, found) => accepted = found,
        }
    }
    accepted
}

fn uses_supported_version(package: &PackageInfo) -> bool {
    package.depends_on(ACTIX_WEB)
        && package
            .framework_version(ACTIX_WEB)
            .is_none_or(|version| version.major == 4)
}

pub(super) fn source_text(syntax: &impl Spanned) -> String {
    let text = syntax.span().source_text().unwrap_or_default();
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(MAX_SOURCE_LENGTH) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line,
    }
}

struct Lists<'a, 'found> {
    file: &'a SourceFile,
    found: &'found mut HashMap<(&'a str, LineColumn), Vec<Expr>>,
    arguments: &'found mut HashMap<(&'a str, LineColumn), MacroArguments>,
}

impl Visit<'_> for Lists<'_, '_> {
    fn visit_item(&mut self, _: &syn::Item) {}

    fn visit_macro(&mut self, call: &Macro) {
        let key = (
            self.file.relative_path.as_str(),
            call.bang_token.span.start(),
        );
        match macro_model(call) {
            Some(MacroModel::List) => {}
            Some(MacroModel::Constant) | None => return,
            Some(_) => {
                let arguments = MacroArguments::of(call);
                for argument in &arguments.expressions {
                    self.visit_expr(argument);
                }
                self.arguments.insert(key, arguments);
                return;
            }
        }
        let members = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(call.tokens.clone());
        let Ok(members) = members else {
            return;
        };
        for member in &members {
            self.visit_expr(member);
        }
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
