use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use camino::Utf8PathBuf;
use proc_macro2::LineColumn;
use semver::Version;
use serde::{Deserialize, Serialize};
use web_doctor_core::rust_rules::TestCode;

pub use web_doctor_core::{
    Baseline, BaselineItem, Category, Confidence, Diagnostic, DiagnosticBuilder, Evidence, FailOn,
    OutputFormat, Profile, RunStats, Severity, SourcePosition, SourceRange, SourceSpan, Summary,
    Suppression, ToolInfo, OUTPUT_SCHEMA_VERSION,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxumDoctor;

impl web_doctor_core::Tool for AxumDoctor {
    const NAME: &'static str = "cargo-axum-doctor";
    const VERSION: &'static str = crate::VERSION;
    const DISPLAY_NAME: &'static str = "axum-doctor";
    const INFORMATION_URI: &'static str = env!("CARGO_PKG_REPOSITORY");
    const FINGERPRINT_KEY: &'static str = "axumDoctorFingerprint";
    const PRUNE_COMMAND: &'static str = "cargo axum-doctor baseline --prune";
}

pub type DoctorReport = web_doctor_core::DoctorReport<AxumDoctor>;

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

    #[must_use]
    pub fn axum_packages(&self) -> Vec<&PackageInfo> {
        self.packages
            .iter()
            .filter(|package| package.depends_on_axum)
            .collect()
    }
}

/// Package information relevant to Axum analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageInfo {
    pub name: String,
    pub version: String,
    pub manifest_path: Utf8PathBuf,
    pub package_root: Utf8PathBuf,
    pub targets: Vec<TargetInfo>,
    pub direct_dependencies: Vec<String>,
    pub depends_on_axum: bool,
    pub axum_version: Option<Version>,
}

impl PackageInfo {
    #[must_use]
    pub fn has_binary_target(&self) -> bool {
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

    #[cfg(feature = "unstable-api")]
    #[must_use]
    pub fn contains(&self, crate_name: &str) -> bool {
        self.versions.contains_key(crate_name)
    }
}

/// Rust source index.
#[derive(Default)]
pub struct SourceIndex {
    pub files: Vec<SourceFile>,
    pub suppressions: Vec<Suppression>,
}

impl SourceIndex {
    pub(crate) fn production_files(&self) -> impl Iterator<Item = &SourceFile> {
        self.files
            .iter()
            .filter(|file| file.target != SourceTarget::Test)
    }

    pub fn package_files<'a>(&'a self, package: &'a str) -> impl Iterator<Item = &'a SourceFile> {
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
pub(crate) enum SourceTarget {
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
    pub(crate) target: SourceTarget,
    pub(crate) view: usize,
    pub(crate) test_code: Rc<TestCode>,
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
    pub(crate) server_ranges: Vec<Range<LineColumn>>,
    pub(crate) serve_calls: Vec<crate::source_index::ServeCall>,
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

    pub(crate) fn parsed(&self) -> Option<&syn::File> {
        (*self.syntax).as_ref().ok()
    }

    pub(crate) fn parsed_source(
        &self,
    ) -> Option<(web_doctor_core::rust_rules::Source<'_>, &syn::File)> {
        Some((self.rust_source(), self.parsed()?))
    }

    #[cfg(feature = "unstable-api")]
    #[must_use]
    pub fn line_text(&self, line: usize) -> Option<&str> {
        self.text.lines().nth(line.saturating_sub(1))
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
    pub(crate) test_only: bool,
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
    pub(crate) test_only: bool,
    #[serde(skip)]
    pub(crate) type_only: bool,
    #[serde(skip)]
    pub(crate) is_absolute: bool,
    #[serde(skip)]
    pub(crate) visibility: Visibility,
}

impl UseImport {
    pub(crate) fn binds(&self, path: &[String]) -> bool {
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
    pub is_handler: bool,
    pub(crate) identifiers: BTreeSet<String>,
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

/// Discovered Axum routes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteIndex {
    pub routes: Vec<RouteInfo>,
    pub routers: Vec<RouterTopology>,
    pub unresolved_references: Vec<UnresolvedRouteReference>,
}

impl RouteIndex {
    pub fn package_routes<'a>(&'a self, package: &'a str) -> impl Iterator<Item = &'a RouteInfo> {
        self.routes
            .iter()
            .filter(move |route| route.package == package)
    }

    #[cfg(feature = "unstable-api")]
    #[must_use]
    pub fn has_path(&self, paths: &[String]) -> bool {
        self.routes.iter().any(|route| paths.contains(&route.path))
    }

    pub(crate) fn package_has_unresolved_routes(&self, package: &str) -> bool {
        self.unresolved_references
            .iter()
            .any(|reference| reference.package == package)
    }

    pub(crate) fn root_routers(&self) -> impl Iterator<Item = &RouterTopology> {
        let children = self
            .routers
            .iter()
            .flat_map(RouterTopology::child_ids)
            .collect::<BTreeSet<_>>();
        self.routers
            .iter()
            .filter(move |router| !children.contains(router.id.as_str()))
    }

    fn package_trees(&self, package: &str) -> Vec<Vec<&RouterTopology>> {
        let by_id = self
            .routers
            .iter()
            .map(|router| (router.id.as_str(), router))
            .collect::<BTreeMap<_, _>>();
        self.root_routers()
            .map(|root| {
                let mut seen = BTreeSet::from([root.id.as_str()]);
                let mut tree = vec![root];
                let mut next = 0;
                while let Some(router) = tree.get(next).copied() {
                    next += 1;
                    for id in router.child_ids().filter(|id| seen.insert(id)) {
                        tree.extend(by_id.get(id));
                    }
                }
                tree
            })
            .filter(|tree| tree.iter().any(|router| router.involves(package)))
            .collect()
    }

    pub(crate) fn package_missing_endpoint(&self, package: &str, paths: &[String]) -> bool {
        self.package_routes(package).next().is_some()
            && !self.package_has_unresolved_routes(package)
            && self.package_trees(package).iter().all(|tree| {
                let lists_endpoint = tree.first().is_some_and(|root| {
                    root.routes
                        .iter()
                        .any(|node| paths.contains(&node.route.path))
                });
                !lists_endpoint
                    && tree
                        .iter()
                        .all(|router| router.unresolved_references.is_empty())
            })
    }

    #[must_use]
    pub fn package_has_fallback(&self, package: &str) -> bool {
        self.package_trees(package)
            .iter()
            .flatten()
            .any(|router| !router.fallbacks.is_empty())
    }

    pub fn package_router_layers<'a>(
        &'a self,
        package: &'a str,
    ) -> impl Iterator<Item = &'a RouterLayer> {
        self.routers
            .iter()
            .flat_map(|router| router.router_layers.iter())
            .filter(move |layer| layer.package == package)
    }

    pub fn package_route_layers<'a>(
        &'a self,
        package: &'a str,
    ) -> impl Iterator<Item = &'a RouteLayer> {
        self.routers
            .iter()
            .flat_map(|router| router.route_layers.iter())
            .filter(move |layer| layer.package == package)
    }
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

/// Route information extracted from source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteInfo {
    pub package: String,
    pub method: HttpMethod,
    pub router_id: String,
    pub declared_path: String,
    pub path: String,
    pub canonical_path: String,
    pub handler_name: Option<String>,
    pub handler_qualified_path: Option<String>,
    pub span: SourceSpan,
    pub layers: Vec<String>,
    pub route_layers: Vec<String>,
    pub router_layers: Vec<String>,
    pub state: Vec<String>,
    pub auth_markers: Vec<String>,
    pub confidence: Confidence,
}

/// Statically inferred Axum router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterTopology {
    pub id: String,
    pub package: String,
    pub label: Option<String>,
    pub span: SourceSpan,
    pub routes: Vec<RouteNode>,
    pub nested: Vec<NestedRouterEdge>,
    pub merges: Vec<MergeEdge>,
    pub fallbacks: Vec<FallbackInfo>,
    pub route_layers: Vec<RouteLayer>,
    pub router_layers: Vec<RouterLayer>,
    pub state: Vec<StateAttachment>,
    pub unresolved_references: Vec<UnresolvedRouteReference>,
    pub confidence: Confidence,
}

impl RouterTopology {
    fn child_ids(&self) -> impl Iterator<Item = &str> {
        let nested = self.nested.iter().map(|edge| &edge.child_router_id);
        let merged = self.merges.iter().map(|edge| &edge.child_router_id);
        nested.chain(merged).flatten().map(String::as_str)
    }

    fn involves(&self, package: &str) -> bool {
        self.package == package
            || self.routes.iter().any(|node| node.route.package == package)
            || self
                .unresolved_references
                .iter()
                .any(|call| call.package == package)
    }
}

/// Route node within a router topology.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteNode {
    pub id: String,
    pub router_id: String,
    pub route: RouteInfo,
}

/// Nested router edge from one router expression to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedRouterEdge {
    pub parent_router_id: String,
    pub child_router_id: Option<String>,
    pub prefix: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
    pub unresolved_reference: Option<String>,
}

/// Merged router edge from one router expression to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeEdge {
    pub parent_router_id: String,
    pub child_router_id: Option<String>,
    pub span: SourceSpan,
    pub confidence: Confidence,
    pub unresolved_reference: Option<String>,
}

/// Fallback handler attached to a router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackInfo {
    pub router_id: String,
    pub handler: Option<String>,
    pub handler_qualified_path: Option<String>,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Route-layer middleware attached to routes that already exist at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteLayer {
    pub router_id: String,
    /// Package that contains the call.
    pub package: String,
    pub layer: String,
    pub span: SourceSpan,
    pub routes_before: usize,
    pub routes_after: usize,
    pub confidence: Confidence,
}

/// Router-layer middleware attached to routes that already exist at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterLayer {
    pub router_id: String,
    /// Package that contains the call.
    pub package: String,
    pub layer: String,
    pub span: SourceSpan,
    pub routes_before: usize,
    pub routes_after: usize,
    pub confidence: Confidence,
}

/// State value attached to a router expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateAttachment {
    pub router_id: String,
    pub state: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Topology reference that static extraction could not resolve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedRouteReference {
    pub package: String,
    pub router_id: String,
    pub kind: UnresolvedRouteReferenceKind,
    pub reference: String,
    pub span: SourceSpan,
    pub confidence: Confidence,
}

/// Kind of unresolved route topology reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnresolvedRouteReferenceKind {
    Nest,
    Merge,
    Router,
    Route,
    Routes,
}

/// Full project snapshot for rules.
pub struct ProjectSnapshot {
    pub workspace: WorkspaceInfo,
    /// Every package in Cargo's resolved graph.
    ///
    /// `build_project_snapshot` fills this index. Checks leave it empty.
    #[cfg(feature = "unstable-api")]
    pub dependencies: DependencyIndex,
    pub source_index: SourceIndex,
    pub route_index: RouteIndex,
    pub cache_key: ScanCacheKey,
}
