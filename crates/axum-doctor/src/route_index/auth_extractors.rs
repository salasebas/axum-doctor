use std::collections::{BTreeMap, BTreeSet};

use syn::visit::Visit;
use syn::ItemFn;
use web_doctor_core::rust_rules::TestCode;
use web_doctor_engine::identifiers::production_identifiers;
use web_doctor_engine::model::SourceFile;
use web_doctor_engine::resolution::{FunctionResolution, FunctionSymbolKey};
use web_doctor_engine::source_index::function_start;

/// The configured authentication extractors that each function names.
#[derive(Default)]
pub(super) struct AuthExtractors(BTreeMap<FunctionSymbolKey, Vec<String>>);

impl AuthExtractors {
    pub(super) fn find(files: &[&SourceFile], names: &[String]) -> Self {
        let mut found = BTreeMap::new();
        for file in files {
            let Some(syntax) = file.parsed() else {
                continue;
            };
            if !names.iter().any(|name| file.text.contains(name)) {
                continue;
            }
            let mut functions = Functions(Vec::new());
            functions.visit_file(syntax);
            for function in functions.0 {
                let identifiers = function_identifiers(function, &file.test_code);
                let named = names
                    .iter()
                    .filter(|name| identifiers.contains(*name))
                    .cloned()
                    .collect::<Vec<_>>();
                if !named.is_empty() {
                    let start = function_start(function).start();
                    found.insert(FunctionSymbolKey::new(file, start), named);
                }
            }
        }
        Self(found)
    }

    /// Returns the extractors of the handler, or none when a candidate has none.
    pub(super) fn of(&self, handler: &FunctionResolution) -> Vec<String> {
        handler
            .candidates
            .iter()
            .map(|candidate| self.0.get(candidate))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }
}

struct Functions<'a>(Vec<&'a ItemFn>);

impl<'a> Visit<'a> for Functions<'a> {
    fn visit_block(&mut self, _: &'a syn::Block) {}

    fn visit_item_fn(&mut self, function: &'a ItemFn) {
        self.0.push(function);
    }
}

fn function_identifiers(function: &ItemFn, tests: &TestCode) -> BTreeSet<String> {
    let mut identifiers = production_identifiers(&function.sig, tests);
    identifiers.extend(production_identifiers(&function.block, tests));
    for attribute in &function.attrs {
        identifiers.extend(production_identifiers(attribute.path(), tests));
    }
    identifiers
}
