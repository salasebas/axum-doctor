# Salvo Doctor

`check_route` reports `SLV2001` when a nonempty segment follows a
[Salvo wildcard](https://salvo.rs/guide/concepts/router.html) such as
`{**rest}`, `{*+rest}`, `{*?rest}`, or their unnamed forms. It skips routes
with custom regular expressions because they can contain slashes.

```rust
use salvo_doctor::check_route;

assert!(check_route("files/{**rest}/edit").is_some());
assert!(check_route("files/edit/{**rest}").is_none());
```
