# Web Doctor

Static diagnostics for Rust web backends, starting with Axum.

```sh
cargo install web-doctor --locked
cargo web-doctor check
cargo web-doctor rules
cargo web-doctor explain AXD3005
cargo web-doctor check --format json
cargo web-doctor check --format sarif --output findings.sarif
```

The installed binary is `cargo-web-doctor`. It runs the Axum analyzer in
process. Run `cargo web-doctor init` to create `web-doctor.toml`.
Existing `axum-doctor.toml`
settings, inline suppressions, and baselines work with either CLI.

The scanner reads source files and runs `cargo metadata` without building or
running your application. Use `--locked --offline` to keep dependency discovery
offline and require an up-to-date lockfile.

See the [project](https://github.com/salasebas/web-doctor) for source and
[analyzer documentation](https://github.com/salasebas/web-doctor/tree/main/crates/axum-doctor/docs).
