# Warp Doctor

Pass the argument to [`warp::path`](https://docs.rs/warp/latest/warp/filters/path/fn.path.html)
to `check_path_segment`. It reports `WRP2001` for an empty string or any string
containing `/`, both of which make `warp::path` panic. This check excludes
`warp::path!` macros.

```rust
use warp_doctor::check_path_segment;

assert!(check_path_segment("users/active").is_some());
assert!(check_path_segment("users").is_none());
```
