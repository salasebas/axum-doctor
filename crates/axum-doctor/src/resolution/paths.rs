use syn::Path;

use crate::model::UseImport;

pub(crate) fn path_segments(path: &Path) -> Option<Vec<String>> {
    let segments = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>();
    (!segments.is_empty()).then_some(segments)
}

pub(crate) const ABSOLUTE: &str = "";

pub(crate) fn rooted_segments(path: &Path) -> Vec<String> {
    let segments = path_segments(path).unwrap_or_default();
    rooted(path.leading_colon.is_some(), segments)
}

pub(crate) fn rooted_target(import: &UseImport) -> Vec<String> {
    rooted(import.is_absolute, import.target.clone())
}

fn rooted(is_absolute: bool, mut path: Vec<String>) -> Vec<String> {
    if is_absolute {
        path.insert(0, ABSOLUTE.to_owned());
    }
    path
}

pub(crate) fn candidate_paths(current_module: &[String], segments: &[String]) -> Vec<Vec<String>> {
    let Some(first) = segments.first() else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    match first.as_str() {
        "crate" => push_non_empty_path(&mut candidates, &segments[1..]),
        "self" => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(&segments[1..]);
            push_non_empty_path(&mut candidates, &path);
        }
        "super" => {
            let mut path = current_module.to_vec();
            let mut index = 0;
            while segments
                .get(index)
                .is_some_and(|segment| segment == "super")
            {
                path.pop();
                index += 1;
            }
            path.extend_from_slice(&segments[index..]);
            push_non_empty_path(&mut candidates, &path);
        }
        _ if segments.len() == 1 => {
            let mut path = current_module.to_vec();
            path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &path);
        }
        _ => {
            let mut local_path = current_module.to_vec();
            local_path.extend_from_slice(segments);
            push_non_empty_path(&mut candidates, &local_path);
            push_non_empty_path(&mut candidates, segments);
        }
    }

    candidates.dedup();
    candidates
}

fn push_non_empty_path(paths: &mut Vec<Vec<String>>, path: &[String]) {
    if !path.is_empty() {
        paths.push(path.to_vec());
    }
}

pub(crate) fn segments(path: &Path) -> Vec<String> {
    path_segments(path).unwrap_or_default()
}

pub(crate) fn last_segment(path: &Path) -> String {
    path.segments
        .last()
        .map(|segment| segment.ident.to_string())
        .unwrap_or_default()
}
