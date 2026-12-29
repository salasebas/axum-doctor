use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};

use crate::model::{FileOverlay, PackageInfo, WorkspaceInfo};
use crate::{DoctorError, DoctorResult};

pub(super) type PackageOverlays<'a> = BTreeMap<Utf8PathBuf, &'a FileOverlay>;

pub(super) struct SourceBoundary<'a> {
    workspace_root: Utf8PathBuf,
    pub(super) member_roots: Arc<BTreeSet<PathBuf>>,
    canonical_roots: BTreeMap<Utf8PathBuf, &'a Utf8Path>,
}

impl<'a> SourceBoundary<'a> {
    pub(super) fn new(workspace: &'a WorkspaceInfo) -> DoctorResult<Self> {
        let mut member_roots = BTreeSet::new();
        let mut canonical_roots = BTreeMap::new();
        for package in &workspace.packages {
            let root = package.package_root.as_path();
            member_roots.insert(root.as_std_path().to_path_buf());
            canonical_roots.insert(canonicalize_utf8(root, "package root")?, root);
        }
        Ok(Self {
            workspace_root: canonicalize_utf8(&workspace.root, "workspace root")?,
            member_roots: Arc::new(member_roots),
            canonical_roots,
        })
    }

    fn owns(&self, root: &Utf8Path, canonical_path: &Utf8Path) -> bool {
        canonical_path.starts_with(&self.workspace_root)
            && canonical_path
                .ancestors()
                .find_map(|p| self.canonical_roots.get(p).copied())
                == Some(root)
    }

    pub(super) fn owns_source(&self, package: &PackageInfo, path: &Utf8Path) -> DoctorResult<bool> {
        Ok(self.owns(
            &package.package_root,
            &canonicalize_utf8(path, "source file")?,
        ))
    }

    pub(super) fn group_overlays<'buf>(
        &self,
        base: &Utf8Path,
        overlays: &'buf [FileOverlay],
    ) -> DoctorResult<BTreeMap<Utf8PathBuf, PackageOverlays<'buf>>> {
        let mut groups = BTreeMap::new();
        for overlay in overlays {
            if has_parent_dir(&overlay.path) {
                continue;
            }
            let path = base.join(&overlay.path);
            let Some(owner) = path
                .ancestors()
                .find(|p| self.member_roots.contains(p.as_std_path()))
            else {
                continue;
            };
            if self.owns(owner, &canonical_existing_ancestor(&path)?) {
                groups
                    .entry(owner.to_owned())
                    .or_insert_with(PackageOverlays::new)
                    .insert(path, overlay);
            }
        }
        Ok(groups)
    }
}

fn canonicalize_utf8(path: &Utf8Path, label: &str) -> DoctorResult<Utf8PathBuf> {
    let canonical = fs::canonicalize(path).map_err(|source| DoctorError::Io {
        message: format!("failed to canonicalize {label} `{path}`"),
        source: source.to_string(),
    })?;
    Utf8PathBuf::from_path_buf(canonical).map_err(|_| DoctorError::Io {
        message: format!("canonical {label} path is not valid UTF-8"),
        source: String::new(),
    })
}

fn canonical_existing_ancestor(path: &Utf8Path) -> DoctorResult<Utf8PathBuf> {
    let mut candidate = path;
    loop {
        if candidate.exists() {
            return canonicalize_utf8(candidate, "overlay path");
        }
        let Some(parent) = candidate.parent() else {
            return Err(DoctorError::Io {
                message: format!("failed to resolve overlay path `{path}`"),
                source: "no existing ancestor".to_string(),
            });
        };
        candidate = parent;
    }
}

fn has_parent_dir(path: &Utf8Path) -> bool {
    path.components()
        .any(|component| matches!(component, Utf8Component::ParentDir))
}
