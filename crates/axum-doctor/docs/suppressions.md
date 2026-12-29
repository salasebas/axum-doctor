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
// web-doctor: begin-ignore AXD7002 reason="legacy config loader"
// ...
// web-doctor: end-ignore AXD7002
```

Reasons are required by default in configuration. A suppression that no longer
matches any diagnostic is reported as `AXD0007` so stale suppressions can be
removed before they hide future findings. Suppressions for a rule that is off are
not reported, because the scan did not look for its findings.
