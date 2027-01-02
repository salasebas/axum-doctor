# Web Doctor Engine

Analyze Cargo workspaces that use a Rust web framework. The engine finds packages,
parses sources, resolves functions, applies configuration, suppressions and
baselines, and provides the command line. You supply the framework.

Implement `Framework` for the checks and `Tool` for the command's name in reports.
Pass both to `run_cli` for a command, or to `Analyzer` for a library. This framework
reports `todo!` in every `async fn`:

```rust
use std::process::ExitCode;

use web_doctor_core::rust_rules::HandlerRule;
use web_doctor_core::{DoctorReport, Tool};
use web_doctor_engine::checks::handlers;
use web_doctor_engine::resolution::{FunctionSymbolKey, Handlers};
use web_doctor_engine::{
    run_cli, Analysis, AnalysisContext, Analyzer, CheckOptions, DoctorResult, Framework,
    RuleExecutionMode, RuleMetadata,
};

const UNFINISHED: RuleMetadata = RuleMetadata::built_in(
    HandlerRule::Placeholder.spec("TNY001"),
    RuleExecutionMode::HandlerBody,
    "https://example.org/tiny-doctor",
);

struct Tiny;

impl Framework for Tiny {
    fn name(&self) -> &'static str {
        "Tiny"
    }

    fn dependency(&self) -> &'static str {
        "tiny-web"
    }

    fn rules(&self) -> &[RuleMetadata] {
        &[UNFINISHED]
    }

    fn analyze(&self, context: AnalysisContext<'_>) -> Analysis {
        let project = context.project();
        let mut keys = Vec::new();
        for file in project.source_index.production_files() {
            for function in file.functions.iter().filter(|function| function.is_async) {
                keys.push(FunctionSymbolKey::new(file, function.range.start));
            }
        }
        let routes = keys.len();
        let found = Handlers::from_iter(keys);
        let mut diagnostics = Vec::new();
        if context.settings().is_enabled(UNFINISHED.id) {
            diagnostics = handlers::check(
                &UNFINISHED,
                project,
                &found,
                HandlerRule::Placeholder,
                "This handler panics when a request reaches it.",
                "Implement the handler.",
            );
        }
        Analysis { diagnostics, routes }
    }

    fn describe_routes(&self, _: AnalysisContext<'_>) -> String {
        String::new()
    }
}

struct TinyDoctor;

impl Tool for TinyDoctor {
    const NAME: &'static str = "cargo-tiny-doctor";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const DISPLAY_NAME: &'static str = "tiny-doctor";
    const INFORMATION_URI: &'static str = "https://example.org/tiny-doctor";
    const FINGERPRINT_KEY: &'static str = "tinyDoctorFingerprint";
    const PRUNE_COMMAND: &'static str = "cargo tiny-doctor baseline --prune";
}

fn command() -> ExitCode {
    run_cli::<TinyDoctor>(&[&Tiny])
}

fn library(options: &CheckOptions) -> DoctorResult<DoctorReport<TinyDoctor>> {
    Analyzer::new(&[&Tiny]).check(options)
}

let analyzer = Analyzer::new(&[&Tiny]);
assert!(analyzer.catalog().find("TNY001").is_some());
assert!(analyzer.catalog().find("AXD4004").is_some());
```

Reports link each rule to `<root>/docs/rules/<ID>.md`, where `<root>` is the last
argument of `RuleMetadata::built_in`.

The catalog also holds the rules that apply to every framework, such as `AXD4004`
for `dbg!`. The engine runs them once for the workspace.

For a rule of your own, pass a `RuleMetadataSpec` to `RuleMetadata::built_in` and
build findings with `diagnostic_builder()`. The engine derives each fingerprint from
the rule ID, package, file, enclosing item and title. For a finding about one route,
call `.fingerprint(route_anchor(method, path))` so that it survives a move within the
file.

See [Adding a framework](https://github.com/salasebas/web-doctor/blob/main/docs/design.md#adding-a-framework)
for the remaining steps. The
[engine tests](https://github.com/salasebas/web-doctor/tree/main/crates/web-doctor-engine/tests/engine)
define small frameworks and check them on temporary workspaces.
