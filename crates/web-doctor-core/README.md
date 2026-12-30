# Web Doctor Core

Shared rule definitions, diagnostic filtering, and reporting for Rust web
analyzers. This library has no dependency on a particular framework.

Register checks against your project facts with `RuleRegistry`. Use
`let settings = registry.settings(&overrides);` to resolve the catalog defaults.
Pass `&settings` to `registry.run(&context, &settings)` and to
`DiagnosticPolicy` for suppressions and baselines. Implement
`Tool` to identify your analyzer in human, JSON, and SARIF reports.

## Reuse Rust checks

Enable the optional `rust-rules` feature with
`cargo add web-doctor-core --features rust-rules`. The checks take borrowed
project data. You choose the rule IDs, files, packages, and handlers. Checks
that read Rust syntax borrow a `syn::File`, so you can parse each file once and
pass the same tree to all of them.

```rust
use web_doctor_core::{rust_rules::docker_latest, RuleMetadata};

let spec = docker_latest::spec("APP01");
let rule = RuleMetadata::built_in(spec, (), "https://example.org/server");
let findings = docker_latest::check(&rule, "api/Dockerfile".as_ref(), "FROM rust:latest");
assert_eq!(findings[0].id, "APP01");
```

Use `HandlerRule` for functions your framework identifies as handlers.
Pass framework-specific messages and remediation to `HandlerRule::check`.

See the [example analyzer](https://github.com/salasebas/web-doctor/blob/main/crates/web-doctor-core/tests/framework/main.rs)
and the [API reference](https://docs.rs/web-doctor-core).
