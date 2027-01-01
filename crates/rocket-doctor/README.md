# Rocket Doctor

`check_route` warns (`RKT2001`) on the first whole `{name}` segment with an ASCII
identifier, ignoring the query string. Use [angle brackets](https://rocket.rs/guide/v0.5/requests/)
to capture a parameter.

```rust
use rocket_doctor::check_route;

assert!(check_route("/users/{id}?<page>").is_some());
assert!(check_route("/users/<id>?<page>").is_none());
```
