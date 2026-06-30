# Suppressions

Inline suppressions are intentionally explicit and local.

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

Reasons are required by default in configuration, though the current MVP only
parses and records them. Future output will report unused suppressions.
