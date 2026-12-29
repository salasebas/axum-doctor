# Web Doctor for Laravel Rust

This independent library checks Laravel Rust routes only. It is not affiliated
with Laravel and does not analyze PHP applications.

Pass a route pattern to `check_route`. The library returns an `LRV2001` error
when a required literal or capture follows a whole `{name?}` segment.
Laravel Rust requires [optional parameters](https://laravel.com/rust/docs/main/routing)
to come last.

```rust
use laravel_rust_doctor::check_route;

assert!(check_route("/archive/{year?}/summary").is_some());
assert!(check_route("/archive/{year?}/{month?}").is_none());
```

The check ignores trailing slashes. It does not scan Rust source.
