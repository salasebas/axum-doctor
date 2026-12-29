use std::collections::{BTreeMap, BTreeSet};

use syn::{Item, Path, Visibility};
use web_doctor_core::rust_rules::is_test_only;

use crate::model::SourceFile;
use crate::route_index::{candidate_paths, rooted_segments, rooted_target};

type Name = Vec<String>;

#[derive(Default)]
pub(super) struct Exports(BTreeSet<Name>);

impl Exports {
    pub(super) fn library(files: &[&SourceFile]) -> Self {
        let mut edges = BTreeMap::<Name, Vec<Name>>::new();
        for file in files {
            if let Some(syntax) = file.parsed() {
                declarations(&mut edges, &mut file.module_path.clone(), &syntax.items);
            }
            for import in file
                .uses
                .iter()
                .filter(|item| item.is_public && !item.test_only)
            {
                let mut source = import.module_path.clone();
                if !import.is_glob {
                    source.push(import.alias.clone());
                    edges
                        .entry(import.module_path.clone())
                        .or_default()
                        .push(source.clone());
                }
                edges
                    .entry(source)
                    .or_default()
                    .extend(candidate_paths(&import.module_path, &rooted_target(import)));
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
        Self(reachable)
    }

    pub(super) fn function(&self, module: &[String], item: &syn::ItemFn) -> bool {
        let mut path = module.to_vec();
        path.push(item.sig.ident.to_string());
        matches!(item.vis, Visibility::Public(_)) && self.0.contains(&path)
    }

    pub(super) fn owner(&self, file: &SourceFile, module: &[String], path: &Path) -> bool {
        let mut name = rooted_segments(path);
        if let Some(import) = file
            .uses
            .iter()
            .find(|import| !import.test_only && import.module_path == module && import.binds(&name))
        {
            name.splice(..1, rooted_target(import));
        }
        candidate_paths(module, &name)
            .iter()
            .any(|path| self.0.contains(path))
    }
}

fn declarations(edges: &mut BTreeMap<Name, Vec<Name>>, module: &mut Name, items: &[Item]) {
    for item in items {
        let (vis, ident, attrs) = match item {
            Item::Mod(item) => {
                if let Some((_, items)) = &item.content {
                    if !is_test_only(&item.attrs) {
                        module.push(item.ident.to_string());
                        declarations(edges, module, items);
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
        if matches!(vis, Visibility::Public(_)) && !is_test_only(attrs) {
            let mut child = module.clone();
            child.push(ident.to_string());
            edges.entry(module.clone()).or_default().push(child);
        }
    }
}
