use std::collections::BTreeMap;
use std::fs;

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};

use crate::model::{FileOverlay, PackageInfo};
use crate::{DoctorError, DoctorResult};

#[derive(Debug, Clone)]
pub(super) struct SourceBoundary {
    workspace_root: Utf8PathBuf,
    package_root: Utf8PathBuf,
}

impl SourceBoundary {
    pub(super) fn new(workspace_root: &Utf8Path, package_root: &Utf8Path) -> DoctorResult<Self> {
        Ok(Self {
            workspace_root: canonicalize_utf8(workspace_root, "workspace root")?,
            package_root: canonicalize_utf8(package_root, "package root")?,
        })
    }

    pub(super) fn source_path_is_inside_workspace(&self, path: &Utf8Path) -> DoctorResult<bool> {
        let canonical_path = canonicalize_utf8(path, "source file")?;
        Ok(is_within(&self.workspace_root, &canonical_path))
    }

    fn overlay_path_is_allowed(&self, path: &Utf8Path) -> DoctorResult<bool> {
        if has_parent_dir(path) {
            return Ok(false);
        }
        let canonical_ancestor = canonical_existing_ancestor(path)?;
        Ok(is_within(&self.workspace_root, &canonical_ancestor)
            && is_within(&self.package_root, &canonical_ancestor))
    }
}

pub(super) fn package_overlays<'a>(
    package: &PackageInfo,
    overlays: &'a [FileOverlay],
    boundary: &SourceBoundary,
) -> DoctorResult<BTreeMap<Utf8PathBuf, &'a FileOverlay>> {
    let mut package_overlays = BTreeMap::new();
    for overlay in overlays {
        if let Some(path) = overlay_path_for_package(package, overlay, boundary)? {
            package_overlays.insert(path, overlay);
        }
    }
    Ok(package_overlays)
}

fn overlay_path_for_package(
    package: &PackageInfo,
    overlay: &FileOverlay,
    boundary: &SourceBoundary,
) -> DoctorResult<Option<Utf8PathBuf>> {
    if has_parent_dir(&overlay.path) {
        return Ok(None);
    }

    if overlay.path.is_absolute() {
        if !overlay.path.starts_with(&package.package_root) {
            return Ok(None);
        }
        if boundary.overlay_path_is_allowed(&overlay.path)? {
            Ok(Some(overlay.path.clone()))
        } else {
            Ok(None)
        }
    } else {
        let path = package.package_root.join(&overlay.path);
        if boundary.overlay_path_is_allowed(&path)? {
            Ok(Some(path))
        } else {
            Ok(None)
        }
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

fn is_within(root: &Utf8Path, path: &Utf8Path) -> bool {
    path == root || path.starts_with(root)
}

fn has_parent_dir(path: &Utf8Path) -> bool {
    path.components()
        .any(|component| matches!(component, Utf8Component::ParentDir))
}
