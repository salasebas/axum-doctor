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

By default, `AXD0006` reports a missing reason even if the suppressed rule
is off. When a rule is off, `AXD0007` skips its directives. Once you enable
the rule, `AXD0007` reports any directives that no longer match a finding.
