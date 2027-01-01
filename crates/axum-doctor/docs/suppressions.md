# Suppressions

Both commands recognize `web-doctor:` and `axum-doctor:` directives.

Inline suppressions are intentionally explicit and local.

Suppression directives are only read from Rust comments. Directive-like text in
strings, raw strings, names, or macro token arguments is ignored.

Suppress the next line or current line:

```rust
// web-doctor: ignore AXD4004 reason="local debugging tool"
dbg!(&config);
```

Suppress a block:

```rust
// web-doctor: begin-ignore AXD8004 reason="crash reporting test route"
// ...
// web-doctor: end-ignore AXD8004
```

By default, a directive without a reason triggers `AXD0006` even if the
suppressed rule is off. When reasons are required, `AXD0007` skips directives
without one. It reports unused directives only for enabled rules.

This includes suppressions for test-only routes and binds. Once the analyzer
excludes the test code, remove any directive that only covered those findings.
An unused directive can fail a check run with `--fail-on warn`.
