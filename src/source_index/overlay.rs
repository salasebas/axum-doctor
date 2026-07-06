use std::collections::BTreeMap;

use camino::Utf8PathBuf;

use crate::model::{FileOverlay, PackageInfo};

pub(super) fn package_overlays<'a>(
    package: &PackageInfo,
    overlays: &'a [FileOverlay],
) -> BTreeMap<Utf8PathBuf, &'a FileOverlay> {
    overlays
        .iter()
        .filter_map(|overlay| {
            overlay_path_for_package(package, overlay).map(|path| (path, overlay))
        })
        .collect()
}

fn overlay_path_for_package(package: &PackageInfo, overlay: &FileOverlay) -> Option<Utf8PathBuf> {
    if overlay.path.is_absolute() {
        overlay
            .path
            .starts_with(&package.package_root)
            .then(|| overlay.path.clone())
    } else {
        Some(package.package_root.join(&overlay.path))
    }
}
