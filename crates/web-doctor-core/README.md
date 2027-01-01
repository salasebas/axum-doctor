# Web Doctor Core

Build a Rust web analyzer with shared rules, filtering, and reports.

1. Register checks with `RuleRegistry`.
2. Resolve defaults and overrides with `let settings = registry.settings(&overrides);`.
3. Pass `&settings` to `registry.run(&context, &settings)` and `DiagnosticPolicy`
   so checks and filtering use the same settings.
4. Implement `Tool` to identify your analyzer in text, JSON, and SARIF reports.

See the [example analyzer](https://github.com/salasebas/web-doctor/blob/main/crates/web-doctor-core/tests/framework/main.rs)
and [API reference](https://docs.rs/web-doctor-core).

## Reuse Rust checks

```sh
cargo add web-doctor-core --features rust-rules
```

Choose a rule ID and pass the file path and contents to the check.

```rust
use web_doctor_core::{rust_rules::docker_latest, RuleMetadata};

let spec = docker_latest::spec("APP01");
let rule = RuleMetadata::built_in(spec, (), "https://example.org/server");
let findings = docker_latest::check(&rule, "api/Dockerfile".as_ref(), "FROM rust:latest");
assert_eq!(findings[0].id, "APP01");
```

For handler checks, parse each file once and share the `syn::File` across rules.
Pass each rule the exact `span.start()..span.end()` ranges of the selected
`syn::ItemFn` nodes, plus your diagnostic message and suggested fix.
