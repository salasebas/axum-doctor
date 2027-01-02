use std::sync::LazyLock;

use syn::{Item, ItemFn, Meta};
use web_doctor_core::rust_rules::{remote_call_in_transaction, HandlerRule};
use web_doctor_core::RuleMetadataSpec;
use web_doctor_engine::checks::{handlers, response_status};
use web_doctor_engine::model::SourceFile;
use web_doctor_engine::resolution::{FunctionSymbolKey, Handlers};
use web_doctor_engine::source_index::function_start;
use web_doctor_engine::{Analysis, AnalysisContext, Framework, RuleExecutionMode, RuleMetadata};

/// Serves functions marked with `#[route("/path")]` and rejects `todo!` in them.
///
/// It also reports unchecked responses and remote calls in transactions anywhere.
pub struct AttributeFramework {
    name: &'static str,
    dependency: &'static str,
    attribute: &'static str,
    rules: LazyLock<[RuleMetadata; 3]>,
}

pub static TINY: AttributeFramework = AttributeFramework {
    name: "Tiny",
    dependency: "tiny-web",
    attribute: "tiny_route",
    rules: LazyLock::new(|| rules(["TNY001", "TNY002", "TNY003"])),
};

pub static MINI: AttributeFramework = AttributeFramework {
    name: "Mini",
    dependency: "mini-web",
    attribute: "mini_route",
    rules: LazyLock::new(|| rules(["MIN001", "MIN002", "MIN003"])),
};

fn rules([placeholder, status, transaction]: [&'static str; 3]) -> [RuleMetadata; 3] {
    let rule =
        |spec: RuleMetadataSpec, mode| RuleMetadata::built_in(spec, mode, "https://example.org");
    [
        rule(
            HandlerRule::Placeholder.spec(placeholder),
            RuleExecutionMode::HandlerBody,
        ),
        rule(
            response_status::spec(status),
            RuleExecutionMode::SourceFileScan,
        ),
        rule(
            remote_call_in_transaction::spec(transaction),
            RuleExecutionMode::SourceFileScan,
        ),
    ]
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

    fn analyze(&self, context: AnalysisContext<'_>) -> Analysis {
        let project = context.project();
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
        let [placeholder, status, transaction] = &*self.rules;
        let is_enabled = |rule: &RuleMetadata| context.settings().is_enabled(rule.id);
        let mut diagnostics = Vec::new();
        if is_enabled(placeholder) {
            diagnostics.extend(handlers::check(
                placeholder,
                project,
                &handlers,
                HandlerRule::Placeholder,
                "This handler panics.",
                "Implement it.",
            ));
        }
        if is_enabled(status) {
            diagnostics.extend(response_status::check(status, context));
        }
        if is_enabled(transaction) {
            diagnostics.extend(handlers::check_transactions(transaction, context));
        }
        Analysis {
            diagnostics,
            routes,
        }
    }

    fn describe_routes(&self, context: AnalysisContext<'_>) -> String {
        context
            .project()
            .source_index
            .production_files()
            .flat_map(|file| self.routes(file))
            .map(|(function, path)| format!("{path} {}\n", function.sig.ident))
            .collect()
    }
}
