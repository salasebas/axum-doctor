# Warp Doctor

Pass the exact argument for [`warp::path`](https://docs.rs/warp/latest/warp/filters/path/fn.path.html)
to `check_path_segment`. The library returns a `WRP2001` error if the string
is empty or contains `/`. Either input makes `warp::path` panic.

```rust
use warp_doctor::check_path_segment;

assert!(check_path_segment("users/active").is_some());
assert!(check_path_segment("users").is_none());
```

This crate provides a library only. It does not scan Rust source or check
`warp::path!` macros.
