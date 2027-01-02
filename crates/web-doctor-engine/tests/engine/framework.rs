use std::sync::LazyLock;

use syn::{Item, ItemFn, Meta};
use web_doctor_core::rust_rules::HandlerRule;
use web_doctor_core::RuleSettings;
use web_doctor_engine::checks::handlers;
use web_doctor_engine::config::DoctorConfig;
use web_doctor_engine::model::{Project, SourceFile};
use web_doctor_engine::resolution::{FunctionSymbolKey, Handlers};
use web_doctor_engine::source_index::function_start;
use web_doctor_engine::{Analysis, Framework, RuleExecutionMode, RuleMetadata};

/// Serves functions marked with `#[route("/path")]` and rejects `todo!` in them.
pub struct AttributeFramework {
    name: &'static str,
    dependency: &'static str,
    attribute: &'static str,
    rules: LazyLock<[RuleMetadata; 1]>,
}

pub static TINY: AttributeFramework = AttributeFramework {
    name: "Tiny",
    dependency: "tiny-web",
    attribute: "tiny_route",
    rules: LazyLock::new(|| [placeholder_rule("TNY001")]),
};

pub static MINI: AttributeFramework = AttributeFramework {
    name: "Mini",
    dependency: "mini-web",
    attribute: "mini_route",
    rules: LazyLock::new(|| [placeholder_rule("MIN001")]),
};

fn placeholder_rule(id: &'static str) -> RuleMetadata {
    RuleMetadata::built_in(
        HandlerRule::Placeholder.spec(id),
        RuleExecutionMode::HandlerBody,
        "https://example.org",
    )
}

impl AttributeFramework {
    fn routes<'a>(&self, file: &'a SourceFile) -> Vec<(&'a ItemFn, String)> {
        let items = file.parsed().map_or(&[][..], |syntax| &syntax.items);
        items
            .iter()
            .filter_map(|item| match item {
                Item::Fn(function) => Some(function),
                _ => None,
            })
            .filter_map(|function| {
                function.attrs.iter().find_map(|attribute| {
                    let Meta::List(route) = &attribute.meta else {
                        return None;
                    };
                    let path = route.parse_args::<syn::LitStr>().ok()?;
                    route
                        .path
                        .is_ident(self.attribute)
                        .then(|| (function, path.value()))
                })
            })
            .collect()
    }
}

impl Framework for AttributeFramework {
    fn name(&self) -> &'static str {
        self.name
    }

    fn dependency(&self) -> &'static str {
        self.dependency
    }

    fn rules(&self) -> &[RuleMetadata] {
        &*self.rules
    }

    fn analyze(
        &self,
        project: &Project,
        _config: &DoctorConfig,
        settings: &RuleSettings<'_>,
    ) -> Analysis {
        let keys = project
            .source_index
            .production_files()
            .flat_map(|file| {
                self.routes(file).into_iter().map(move |(function, _)| {
                    FunctionSymbolKey::new(file, function_start(function).start())
                })
            })
            .collect::<Vec<_>>();
        let routes = keys.len();
        let handlers = Handlers::from_iter(keys);
        let diagnostics = self
            .rules
            .iter()
            .filter(|rule| settings.is_enabled(rule.id))
            .flat_map(|rule| {
                handlers::check(
                    rule,
                    project,
                    &handlers,
                    HandlerRule::Placeholder,
                    "This handler panics.",
                    "Implement it.",
                )
            })
            .collect();
        Analysis {
            diagnostics,
            routes,
        }
    }

    fn describe_routes(
        &self,
        project: &Project,
        _config: &DoctorConfig,
        _settings: &RuleSettings<'_>,
    ) -> String {
        project
            .source_index
            .production_files()
            .flat_map(|file| self.routes(file))
            .map(|(function, path)| format!("{path} {}\n", function.sig.ident))
            .collect()
    }
}
