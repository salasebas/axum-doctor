# Rocket Doctor

Pass a Rocket route to `check_route`. The library returns an `RKT2001` warning
for the first whole `{name}` segment with an ASCII identifier. Rocket uses
[angle brackets for dynamic parameters](https://rocket.rs/guide/v0.5/requests/).

```rust
use rocket_doctor::check_route;

assert!(check_route("/users/{id}?<page>").is_some());
assert!(check_route("/users/<id>?<page>").is_none());
```

The check ignores the query string. This crate provides a library only.
It does not scan Rust source.
