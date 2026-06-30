# Extensions

The MVP keeps rules compiled into the crate. The internal shape is split into
config, workspace discovery, source index, route index, rule engine, rules, and
output modules so those pieces can become separate crates later:

- `axum-doctor-core`
- `axum-doctor-rules`
- `cargo-axum-doctor`

Future extension options should prefer:

1. compiled rule packs behind feature flags
2. external process plugins that exchange JSON over stdin/stdout

Dynamic loading of Rust `.so` / `.dll` plugins is intentionally avoided because
Rust does not have a stable plugin ABI.
