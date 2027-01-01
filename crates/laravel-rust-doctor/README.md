# Web Doctor for Laravel Rust

`check_route` reports `LRV2001` when a required segment follows an
[optional parameter](https://laravel.com/rust/docs/main/routing) such as
`{year?}`. It ignores trailing slashes.

This independent library checks Laravel Rust patterns only. It has no
affiliation with Laravel and does not analyze PHP applications.

```rust
use laravel_rust_doctor::check_route;

assert!(check_route("/archive/{year?}/summary").is_some());
assert!(check_route("/archive/{year?}/{month?}").is_none());
```
