# Web Doctor for Laravel Rust

Pass one or more quoted Laravel Rust route patterns to `check`. This independent
tool has no affiliation with Laravel and does not scan PHP applications.

```sh
cargo install laravel-doctor --locked
cargo laravel-doctor check '/archive/{year}/{month?}' '/users/{id}'
```

[Optional parameters](https://laravel.com/rust/docs/main/routing) must come last.
The following command reports `LRV2001` because `summary` follows `{year?}`.

```sh
cargo laravel-doctor check '/archive/{year?}/summary'
```

The command exits with `0` for no findings, `1` for findings, `2` for a usage error,
or `4` if it cannot write the report. Closing the pipe early, as with `| head`, does
not change the code.

## Rust API

`laravel-doctor` re-exports `check_route` from `laravel-rust-doctor`.

```rust
use laravel_doctor::check_route;

assert!(check_route("/archive/{year}/{month?}").is_none());
assert!(check_route("/archive/{year?}/summary").is_some());
```
