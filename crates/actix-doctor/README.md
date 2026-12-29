# Actix Doctor

Pass an Actix Web route pattern to `check_route`. The library returns an
`ACT2001` warning for the first whole `:name` segment with an ASCII identifier.
Actix Web matches that text literally. Use [braces to capture a path
parameter](https://actix.rs/docs/url-dispatch/).

```rust
use actix_doctor::check_route;

assert!(check_route("/users/:id").is_some());
assert!(check_route("/users/{id}").is_none());
```

The check skips routes with custom regular expressions. This crate provides
a library only. It does not scan Rust source.
