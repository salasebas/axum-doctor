# Web Doctor for Laravel Rust

This independent tool checks Laravel Rust route patterns. It has no affiliation
with Laravel and does not analyze PHP applications.

## Check route patterns

Install the Cargo command and pass one or more quoted patterns to `check`.

```sh
cargo install laravel-doctor --locked
cargo laravel-doctor check '/archive/{year}/{month?}' '/users/{id}'
```

Laravel Rust requires [optional parameters](https://laravel.com/rust/docs/main/routing)
to come last. The following command reports `LRV2001` because `summary` follows
the optional `{year?}` parameter.

```sh
cargo laravel-doctor check '/archive/{year?}/summary'
```

You can also run `cargo-laravel-doctor check` directly. The command exits with
`0` for no findings, `1` for findings, or `2` for a usage error. It checks only
the order of route segments and does not scan files.

## Use the Rust API

`laravel-doctor` re-exports `check_route` from `laravel-rust-doctor`.

```rust
use laravel_doctor::check_route;

assert!(check_route("/archive/{year}/{month?}").is_none());
assert!(check_route("/archive/{year?}/summary").is_some());
```
