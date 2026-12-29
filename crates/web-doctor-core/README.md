# Web Doctor Core

Shared rule definitions, diagnostic filtering, and reporting for Rust web
analyzers. This library has no dependency on a particular framework.

Register checks against your project facts with `RuleRegistry`. Use
`DiagnosticPolicy` for overrides, suppressions, and baselines. Implement
`Tool` to identify your analyzer in human, JSON, and SARIF reports.

See the [example analyzer](https://github.com/salasebas/web-doctor/blob/main/crates/web-doctor-core/tests/framework/main.rs)
and the [API reference](https://docs.rs/web-doctor-core).
