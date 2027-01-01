# Web Doctor

Run Web Doctor from your Axum project to check routes, middleware, and handlers.

```sh
cargo install web-doctor --locked
cargo web-doctor check
cargo web-doctor rules
cargo web-doctor explain AXD3005
cargo web-doctor check --format json
cargo web-doctor check --format sarif --output findings.sarif
```

Run `cargo web-doctor init` to create `web-doctor.toml`. You can also keep your
existing `axum-doctor.toml`, inline suppressions, and baselines.

Web Doctor runs `cargo metadata` and reads source files without building or
running your app. Use `--locked --offline` to prevent lockfile changes and
network access.

See the [Axum analyzer guide](https://github.com/salasebas/web-doctor/tree/main/crates/axum-doctor)
for configuration and CI options.
