use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use ignore::WalkBuilder;
use web_doctor_engine::source_index::with_forward_slashes;

const MAX_DEPTH: usize = 8;
const MAX_FILE_BYTES: u64 = 512 * 1024;
const SKIPPED_DIRECTORIES: [&str; 6] = [
    ".git",
    ".devcontainer",
    "examples",
    "node_modules",
    "target",
    "tests",
];
const WORKLOADS: [&str; 5] = [
    "Deployment",
    "StatefulSet",
    "DaemonSet",
    "Pod",
    "ReplicaSet",
];
const PROBES: [&str; 3] = ["livenessProbe:", "readinessProbe:", "startupProbe:"];
pub(super) struct ContainerFile {
    pub(super) path: Utf8PathBuf,
    pub(super) has_probe: bool,
    text: String,
}

impl ContainerFile {
    fn read(root: &Utf8Path, path: &Utf8Path) -> Option<Self> {
        let name = path.file_name()?.to_ascii_lowercase();
        let is_image = name == "containerfile"
            || name == "dockerfile"
            || name.starts_with("dockerfile.")
            || name.ends_with(".dockerfile");
        let is_yaml = matches!(path.extension(), Some("yml" | "yaml"));
        if !is_image && !is_yaml {
            return None;
        }
        if fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
            return None;
        }
        let text = fs::read_to_string(path).ok()?;
        let has_probe = if is_image {
            text.lines().any(|line| {
                let mut words = line.split_whitespace();
                words
                    .next()
                    .is_some_and(|word| word.eq_ignore_ascii_case("HEALTHCHECK"))
                    && words.next().is_some_and(|word| word != "NONE")
            })
        } else if name.contains("compose") {
            false
        } else if text.contains("apiVersion:") && WORKLOADS.iter().any(|kind| has_kind(&text, kind))
        {
            PROBES.iter().any(|probe| text.contains(probe))
        } else {
            return None;
        };
        Some(Self {
            path: with_forward_slashes(path.strip_prefix(root).unwrap_or(path)),
            has_probe,
            text,
        })
    }
    pub(super) fn mentions(&self, names: &[&str]) -> bool {
        let is_part_of_name = |char: char| char.is_ascii_alphanumeric() || "-_".contains(char);
        self.text
            .split(|char| !is_part_of_name(char))
            .any(|word| names.contains(&word))
    }

    pub(super) fn builds_with_cargo(&self) -> bool {
        self.text.contains("cargo build") || self.text.contains("cargo install")
    }
}

fn has_kind(text: &str, kind: &str) -> bool {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("kind:"))
        .any(|value| value.trim().trim_matches(['"', '\'']) == kind)
}

pub(super) fn container_files(root: &Utf8Path, respect_gitignore: bool) -> Vec<ContainerFile> {
    let mut files = WalkBuilder::new(root)
        .standard_filters(respect_gitignore)
        .hidden(false)
        .max_depth(Some(MAX_DEPTH))
        .filter_entry(|entry| {
            entry.depth() == 0
                || entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| !SKIPPED_DIRECTORIES.contains(&name))
        })
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .filter_map(|entry| Utf8PathBuf::from_path_buf(entry.into_path()).ok())
        .filter_map(|path| ContainerFile::read(root, &path))
        .collect::<Vec<_>>();
    files.sort_by(|left, right| left.path.cmp(&right.path));
    files
}
