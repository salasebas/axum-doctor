# Web Doctor Core

Build a Rust web analyzer with shared rules, filtering, and reports.

1. Register checks with `RuleRegistry`.
2. Resolve defaults and overrides with `let settings = registry.settings(&overrides);`.
   Chain `.with_profile(profile)` to skip rules marked `before_release()` in `dev`.
3. Pass `&settings` to `registry.run(&context, &settings)` and `DiagnosticPolicy`
   so checks and filtering use the same settings.
4. Implement `Tool` to identify your analyzer in text, JSON, and SARIF reports.

See the [example analyzer](https://github.com/salasebas/web-doctor/blob/main/crates/web-doctor-core/tests/framework/main.rs)
and [API reference](https://docs.rs/web-doctor-core).

## Reuse Rust checks

```sh
cargo add web-doctor-core --features rust-rules
```

Choose a rule ID and pass the check the facts your analyzer collected.

```rust
use web_doctor_core::rust_rules::missing_lockfile::{self, Lockfile};
use web_doctor_core::RuleMetadata;

let spec = missing_lockfile::spec("APP01");
let rule = RuleMetadata::built_in(spec, (), "https://example.org/server");
let findings = missing_lockfile::check(&rule, Lockfile::Missing, ["api"]);
assert_eq!(findings[0].id, "APP01");
```

For handler checks, parse each file once and share the `syn::File` across rules.
Pass each rule the exact `span.start()..span.end()` ranges of the selected
`syn::ItemFn` nodes, plus your diagnostic message and suggested fix.
