# Salvo Doctor

Pass a Salvo route pattern to `check_route`. The library returns an `SLV2001`
error when a nonempty segment follows a whole wildcard segment.
The [Salvo router](https://salvo.rs/guide/concepts/router.html) supports
`{**rest}`, `{*+rest}`, `{*?rest}`, and their unnamed forms.

```rust
use salvo_doctor::check_route;

assert!(check_route("files/{**rest}/edit").is_some());
assert!(check_route("files/edit/{**rest}").is_none());
```

The check skips patterns with [custom regular expressions](https://github.com/salvo-rs/salvo/blob/main/crates/core/src/routing/filters/path.rs)
because they can contain slashes. This library does not scan Rust source.
