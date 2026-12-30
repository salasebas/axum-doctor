use std::collections::{BTreeMap, BTreeSet};

use syn::{Item, Path, Visibility};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::{SourceFile, UseImport};
use crate::route_index::{candidate_paths, rooted_segments, rooted_target, ABSOLUTE};

type Name = Vec<String>;

#[derive(Default)]
pub(super) struct Exports {
    reachable: BTreeSet<Name>,
    declared: BTreeSet<Name>,
}

impl Exports {
    pub(super) fn library(files: &[&SourceFile]) -> Self {
        let mut edges = BTreeMap::<Name, Vec<Name>>::new();
        let mut declared = BTreeSet::new();
        for file in files {
            if let Some(syntax) = file.parsed() {
                declarations(
                    &mut edges,
                    &mut declared,
                    &mut file.module_path.clone(),
                    &syntax.items,
                );
            }
            for import in file
                .uses
                .iter()
                .filter(|item| item.is_public && !item.test_only)
            {
                let mut source = import.module_path.clone();
                if !import.is_glob {
                    source.push(import.alias.clone());
                    if declared.contains(&source) {
                        source.pop();
                    } else {
                        edges
                            .entry(import.module_path.clone())
                            .or_default()
                            .push(source.clone());
                    }
                }
                let target = imported(file, &import.module_path, rooted_target(import));
                edges
                    .entry(source)
                    .or_default()
                    .extend(candidate_paths(&import.module_path, &target));
            }
        }

        let mut reachable = BTreeSet::new();
        let mut pending = vec![Vec::new()];
        while let Some(path) = pending.pop() {
            if let Some(children) = edges.remove(&path) {
                pending.extend(children);
            }
            reachable.insert(path);
        }
        Self {
            reachable,
            declared,
        }
    }

    pub(super) fn function(&self, module: &[String], item: &syn::ItemFn) -> bool {
        let mut path = module.to_vec();
        path.push(item.sig.ident.to_string());
        matches!(item.vis, Visibility::Public(_)) && self.reachable.contains(&path)
    }

    pub(super) fn owner(&self, file: &SourceFile, module: &[String], path: &Path) -> bool {
        let name = imported(file, module, rooted_segments(path));
        let candidates = candidate_paths(module, &name);
        if candidates.iter().any(|path| self.contains(path)) {
            return true;
        }
        if name.len() != 1 || candidates.iter().any(|path| self.declared.contains(path)) {
            return false;
        }
        file.uses
            .iter()
            .filter(|import| !import.test_only && import.is_glob && import.module_path == module)
            .any(|import| {
                let mut target = rooted_target(import);
                target.extend_from_slice(&name);
                candidate_paths(module, &target)
                    .iter()
                    .any(|path| self.contains(path))
            })
    }

    pub(super) fn contains(&self, path: &[String]) -> bool {
        self.reachable.contains(path)
    }
}

pub(super) fn qualified(file: &SourceFile, module: &[String], path: &Path) -> Name {
    let mut name = imported(file, module, rooted_segments(path));
    if name.first().is_some_and(|root| root == ABSOLUTE) {
        name.remove(0);
    }
    name
}

pub(super) fn module_imports<'a, 'file: 'a>(
    file: &'file SourceFile,
    module: &'a [String],
    path: &'a [String],
) -> impl Iterator<Item = &'file UseImport> + 'a {
    file.uses.iter().filter(move |import| {
        if import.test_only || !import.binds(path) || import.module_path != module {
            return false;
        }
        path.len() == 1
            || !file.modules.iter().any(|child| {
                !child.test_only
                    && child.name == import.alias
                    && child
                        .module_path
                        .split_last()
                        .is_some_and(|(_, parent)| parent == module)
            })
    })
}

fn imported(file: &SourceFile, module: &[String], mut name: Name) -> Name {
    let mut seen = BTreeSet::new();
    let binding = |path: &[String]| module_imports(file, module, path).next();
    while let Some(import) = binding(&name) {
        if import.target.first() == Some(&import.alias) || !seen.insert(&import.alias) {
            break;
        }
        name.splice(..1, rooted_target(import));
    }
    name
}

fn declarations(
    edges: &mut BTreeMap<Name, Vec<Name>>,
    declared: &mut BTreeSet<Name>,
    module: &mut Name,
    items: &[Item],
) {
    for item in items {
        let (vis, ident, attrs) = match item {
            Item::Mod(item) => {
                if let Some((_, items)) = &item.content {
                    if !is_test_only(&item.attrs) {
                        module.push(item.ident.to_string());
                        declarations(edges, declared, module, items);
                        module.pop();
                    }
                }
                (&item.vis, &item.ident, &item.attrs)
            }
            Item::Fn(item) => (&item.vis, &item.sig.ident, &item.attrs),
            Item::Struct(item) => (&item.vis, &item.ident, &item.attrs),
            Item::Enum(item) => (&item.vis, &item.ident, &item.attrs),
            Item::Union(item) => (&item.vis, &item.ident, &item.attrs),
            Item::Trait(item) => (&item.vis, &item.ident, &item.attrs),
            Item::Type(item) => (&item.vis, &item.ident, &item.attrs),
            _ => continue,
        };
        if is_test_only(attrs) {
            continue;
        }
        let mut child = module.clone();
        child.push(ident.to_string());
        if !matches!(item, Item::Fn(_)) {
            declared.insert(child.clone());
        }
        if matches!(vis, Visibility::Public(_)) {
            edges.entry(module.clone()).or_default().push(child);
        }
    }
}
