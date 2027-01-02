use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use camino::Utf8PathBuf;
use proc_macro2::LineColumn;
use semver::Version;
use serde::{Deserialize, Serialize};
use web_doctor_core::rust_rules::TestCode;
use web_doctor_core::{SourceSpan, Suppression};

/// Workspace information from Cargo metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub root: Utf8PathBuf,
    pub manifest_path: Utf8PathBuf,
    pub packages: Vec<PackageInfo>,
    pub selected_packages: Vec<String>,
    pub cargo_lock_exists: bool,
}

impl WorkspaceInfo {
    pub fn selected(&self) -> impl Iterator<Item = &PackageInfo> {
        self.packages
            .iter()
            .filter(|package| self.selected_packages.contains(&package.name))
    }

    /// The selected packages that depend on `framework`.
    pub fn selected_with<'a>(
        &'a self,
        framework: &'a str,
    ) -> impl Iterator<Item = &'a PackageInfo> {
        self.selected()
            .filter(move |package| package.depends_on(framework))
    }

    #[must_use]
    pub fn package(&self, name: &str) -> Option<&PackageInfo> {
        self.packages.iter().find(|package| package.name == name)
    }
}

/// Package information relevant to the analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageInfo {
    pub name: String,
    pub version: String,
    pub manifest_path: Utf8PathBuf,
    pub package_root: Utf8PathBuf,
    pub targets: Vec<TargetInfo>,
    pub direct_dependencies: Vec<String>,
    /// The supported web frameworks that the package depends on, by crate name.
    ///
    /// The version is the one its code uses, or `None` when its dependencies disagree.
    pub frameworks: BTreeMap<String, Option<Version>>,
}

impl PackageInfo {
    #[must_use]
    pub fn depends_on(&self, framework: &str) -> bool {
        self.frameworks.contains_key(framework)
    }

    #[must_use]
    pub fn framework_version(&self, framework: &str) -> Option<&Version> {
        self.frameworks.get(framework)?.as_ref()
    }

    #[must_use]
    pub(crate) fn has_binary_target(&self) -> bool {
        self.targets.iter().any(|target| target.is_binary())
    }
}

/// Cargo target information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetInfo {
    pub name: String,
    pub kind: Vec<String>,
    pub src_path: Utf8PathBuf,
}

impl TargetInfo {
    #[must_use]
    pub fn is_binary(&self) -> bool {
        self.kind.iter().any(|kind| kind == "bin")
    }
}

/// Dependency versions indexed by crate name.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyIndex {
    pub versions: BTreeMap<String, BTreeSet<String>>,
}

impl DependencyIndex {
    #[must_use]
    pub fn versions_for(&self, crate_name: &str) -> Option<&BTreeSet<String>> {
        self.versions.get(crate_name)
    }
}

/// Rust source index.
#[derive(Default)]
pub struct SourceIndex {
    pub files: Vec<SourceFile>,
    pub suppressions: Vec<Suppression>,
}

impl SourceIndex {
    pub fn production_files(&self) -> impl Iterator<Item = &SourceFile> {
        self.files
            .iter()
            .filter(|file| file.target != SourceTarget::Test)
    }

    pub(crate) fn package_files<'a>(
        &'a self,
        package: &'a str,
    ) -> impl Iterator<Item = &'a SourceFile> {
        self.files
            .iter()
            .filter(move |file| file.package == package)
    }

    /// One entry for each real file, however many symlinks lead to it.
    pub(crate) fn distinct_files(&self) -> impl Iterator<Item = &SourceFile> {
        let mut seen = BTreeSet::new();
        self.files
            .iter()
            .filter(move |file| seen.insert((&file.package, &file.relative_path)))
    }

    pub(crate) fn unparsed(&self) -> impl Iterator<Item = (&SourceFile, &syn::Error)> {
        self.distinct_files()
            .filter_map(|file| Some((file, (*file.syntax).as_ref().err()?)))
    }

    #[must_use]
    pub fn contains_any(&self, package: &str, needles: &[&str]) -> bool {
        self.production_files()
            .filter(|file| file.package == package)
            .any(|file| {
                needles
                    .iter()
                    .any(|needle| file.production_text().contains(needle))
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceTarget {
    Test,
    Binary(Utf8PathBuf),
    Library { package: String, name: String },
    Detached(String),
}

/// One source file as the module at one of its paths.
///
/// Each production target and module path has its own view. All views share one parse.
pub struct SourceFile {
    pub package: String,
    /// Absolute path the scan found, which can be a symlink.
    pub path: Utf8PathBuf,
    /// `path` from the package root.
    pub scanned_path: Utf8PathBuf,
    /// Path of the real file from the workspace root, even for a single selected package.
    /// Findings and suppressions use this path.
    pub relative_path: Utf8PathBuf,
    pub module_path: Vec<String>,
    pub text: Rc<str>,
    pub target: SourceTarget,
    pub view: usize,
    pub test_code: Rc<TestCode>,
    pub(crate) masked_text: Option<Rc<str>>,
    pub(crate) syntax: Rc<syn::Result<syn::File>>,
    pub modules: Vec<ModuleDeclaration>,
    pub uses: Vec<UseImport>,
    pub functions: Vec<FunctionInfo>,
    pub(crate) constants: Vec<ItemDeclaration>,
    pub(crate) type_names: Vec<ItemDeclaration>,
    pub(crate) macro_rules: Vec<(Vec<String>, String)>,
    pub(crate) real_module_path: Vec<String>,
    pub(crate) diagnostic_scopes: OnceCell<Vec<DiagnosticScope>>,
    pub overlay_version: Option<String>,
    pub content_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiagnosticScope {
    pub range: Range<LineColumn>,
    pub symbol: String,
}

impl SourceFile {
    pub(crate) fn production_text(&self) -> &str {
        self.masked_text.as_deref().unwrap_or(&self.text)
    }

    pub(crate) fn production_functions(&self) -> impl Iterator<Item = &FunctionInfo> {
        self.functions.iter().filter(|function| !function.test_only)
    }

    pub(crate) fn rust_source(&self) -> web_doctor_core::rust_rules::Source<'_> {
        web_doctor_core::rust_rules::Source {
            package: &self.package,
            path: &self.relative_path,
            text: self.production_text(),
        }
    }

    pub fn parsed(&self) -> Option<&syn::File> {
        (*self.syntax).as_ref().ok()
    }

    pub(crate) fn parsed_source(
        &self,
    ) -> Option<(web_doctor_core::rust_rules::Source<'_>, &syn::File)> {
        Some((self.rust_source(), self.parsed()?))
    }

    #[must_use]
    pub fn span_at(&self, line: usize, column: usize) -> SourceSpan {
        SourceSpan::new(self.relative_path.clone(), line, column)
    }
}

/// Module declaration found in a Rust source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleDeclaration {
    pub name: String,
    pub module_path: Vec<String>,
    pub kind: ModuleKind,
    pub span: SourceSpan,
    #[serde(skip)]
    pub(crate) visibility: Visibility,
    #[serde(skip)]
    pub test_only: bool,
}

/// Whether a module declaration is inline or resolved through Rust file layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModuleKind {
    Inline,
    FileBacked,
}

/// `use` or `pub use` item found in a source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseImport {
    pub module_path: Vec<String>,
    pub alias: String,
    pub target: Vec<String>,
    pub is_public: bool,
    pub is_glob: bool,
    pub span: SourceSpan,
    #[serde(skip)]
    pub test_only: bool,
    #[serde(skip)]
    pub type_only: bool,
    #[serde(skip)]
    pub is_absolute: bool,
    #[serde(skip)]
    pub(crate) visibility: Visibility,
}

impl UseImport {
    pub fn binds(&self, path: &[String]) -> bool {
        !self.is_glob && path.first() == Some(&self.alias) && (path.len() > 1 || !self.type_only)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Visibility {
    Public,
    Restricted(Vec<String>),
    #[default]
    Private,
}

impl Visibility {
    pub(crate) fn new(visibility: &syn::Visibility, module: &[String]) -> Self {
        let restricted = match visibility {
            syn::Visibility::Public(_) => return Self::Public,
            syn::Visibility::Inherited => return Self::Private,
            syn::Visibility::Restricted(restricted) => restricted,
        };
        let mut scope = module.to_vec();
        for segment in &restricted.path.segments {
            match segment.ident.to_string().as_str() {
                "crate" => scope.clear(),
                "self" => {}
                "super" => {
                    scope.pop();
                }
                name => scope.push(name.to_owned()),
            }
        }
        Self::Restricted(scope)
    }

    pub(crate) fn reaches(&self, module: &[String], owner: &[String]) -> bool {
        match self {
            Self::Public => true,
            Self::Restricted(scope) => module.starts_with(scope),
            Self::Private => module.starts_with(owner),
        }
    }
}

/// Function-level source information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionInfo {
    pub name: String,
    pub module_path: Vec<String>,
    pub is_async: bool,
    pub range: Range<LineColumn>,
    pub(crate) visibility: Visibility,
    pub(crate) test_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemDeclaration {
    pub(crate) name: String,
    pub(crate) module_path: Vec<String>,
    pub(crate) visibility: Visibility,
    pub(crate) test_only: bool,
}

/// In-memory file text supplied by editor or future LSP integrations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOverlay {
    /// Relative paths start at the package root for a single selected package and at the
    /// workspace root otherwise. Absolute paths are also accepted.
    pub path: Utf8PathBuf,
    pub text: String,
    pub version: String,
}

impl FileOverlay {
    #[must_use]
    pub fn new(
        path: impl Into<Utf8PathBuf>,
        text: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            text: text.into(),
            version: version.into(),
        }
    }
}

/// Cache inputs for editor and introduced-only scans.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanCacheKey {
    pub files: Vec<FileCacheKey>,
    pub config_hash: String,
    pub cargo_metadata_hash: String,
    pub graph_version: String,
}

/// Per-file cache input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCacheKey {
    pub package: String,
    /// Scanned path relative to the package root, which can be a symlink.
    pub path: Utf8PathBuf,
    /// Real file path relative to the workspace root.
    pub real_path: Utf8PathBuf,
    pub content_hash: String,
    pub overlay_version: Option<String>,
}

/// HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Trace,
    Any,
}

impl HttpMethod {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
            Self::Trace => "TRACE",
            Self::Any => "ANY",
        }
    }

    #[must_use]
    pub const fn is_mutating(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Patch | Self::Delete)
    }
}

/// The workspace and sources that every framework analyzes.
pub struct Project {
    pub workspace: WorkspaceInfo,
    pub source_index: SourceIndex,
    pub cache_key: ScanCacheKey,
}
