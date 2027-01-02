# Actix Doctor

`check_route` warns (`ACT2001`) on the first whole `:name` segment with an ASCII
identifier. Actix Web matches it literally. Use [braces](https://actix.rs/docs/url-dispatch/)
to capture a parameter. The check skips routes with custom regular expressions.

```rust
use actix_doctor::check_route;

assert!(check_route("/users/:id").is_some());
assert!(check_route("/users/{id}").is_none());
```

`ActixWeb` finds the routes and handlers of Actix Web 4 applications for an analyzer of
[`web-doctor-engine`](https://docs.rs/web-doctor-engine). It has no rules yet.
