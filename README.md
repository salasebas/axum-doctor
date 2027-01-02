# Web Doctor

`cargo web-doctor` checks Axum projects for duplicate routes, outdated path
syntax, and other issues. Each finding includes a rule ID and a suggested fix.
The CLI and report formats are experimental.

## Check an Axum project

Run these commands from your project directory.

```sh
cargo install web-doctor --locked
cargo web-doctor check
```

Use `--manifest-path path/to/Cargo.toml` to select another project. The scanner
runs `cargo metadata` and reads source files without building or running your app.
Use `--locked --offline` to prevent lockfile changes and network access.

```sh
cargo web-doctor rules
cargo web-doctor explain AXD3006
cargo web-doctor check --format json
cargo web-doctor check --profile ci --format sarif --output findings.sarif
```

Run `cargo web-doctor init` to create `web-doctor.toml`. Rules that depend on
your project are off by default. For example, set `AXD6001 = "error"` under `[rules]` to flag
HTTP clients created in handlers.
See the [rule catalog](crates/axum-doctor/docs/rules.md) and
[Axum analyzer guide](crates/axum-doctor).

## Other frameworks

These libraries check individual patterns or segments you supply.

| Library | What it checks |
| --- | --- |
| [actix-doctor](crates/actix-doctor) | Colon-style parameters such as `/users/:id` |
| [rocket-doctor](crates/rocket-doctor) | Braces in place of Rocket's `<id>` syntax |
| [warp-doctor](crates/warp-doctor) | Empty strings or slashes in `warp::path` arguments |
| [salvo-doctor](crates/salvo-doctor) | Wildcards followed by another segment |
| [laravel-rust-doctor](crates/laravel-rust-doctor) | Required segments after optional parameters |

[laravel-doctor](crates/laravel-doctor) also provides a Cargo command for
Laravel Rust patterns.

```sh
cargo install laravel-doctor --locked
cargo laravel-doctor check '/archive/{year?}/{month?}'
```

## Development

See the [contributor guide](CONTRIBUTING.md) for local checks and the
[architecture](docs/design.md) for how analyzers share rules and reports
through [web-doctor-core](crates/web-doctor-core) and
[web-doctor-engine](crates/web-doctor-engine).
