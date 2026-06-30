# Suppressions

Inline suppressions are intentionally explicit and local.

Suppression directives are only read from Rust comments. Directive-like text in
strings, raw strings, names, or macro token arguments is ignored.

Suppress the next line or current line:

```rust
// axum-doctor: ignore AXD3005 reason="public demo app"
let cors = CorsLayer::permissive();
```

Suppress a block:

```rust
// axum-doctor: begin-ignore AXD7002 reason="legacy config loader"
// ...
// axum-doctor: end-ignore AXD7002
```

Reasons are required by default in configuration. A suppression that no longer
matches any diagnostic is reported as `AXD0007` so stale suppressions can be
removed before they hide future findings.
