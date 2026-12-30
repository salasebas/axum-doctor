# Web Doctor

Static diagnostics for Rust web backends, starting with Axum.

Web Doctor reads your Cargo workspace and Rust source to flag issues such as
duplicate routes, missing request timeouts, and invalid route layers. Each
finding includes a rule ID and guidance on how to address it.

## Quick start

```sh
cargo install web-doctor --locked
cargo web-doctor check
```

Run the check from a project directory, or pass `--manifest-path` to select a
Cargo manifest. Use `rules` to browse checks and `explain` to look up a finding.

```sh
cargo web-doctor init
cargo web-doctor rules
cargo web-doctor explain AXD3005
cargo web-doctor explain AXD3005 --format json
cargo web-doctor check --format json
cargo web-doctor check --profile ci --format sarif --output findings.sarif
```

`cargo web-doctor init` writes `web-doctor.toml` in a new workspace.
The catalog shows which rules run by default. To enable the opt-in check for
permissive CORS, set `AXD3005 = "error"` under `[rules]`. See the
[rule configuration](crates/axum-doctor/docs/rules.md#configure-a-rule).

The scanner runs `cargo metadata` and reads files locally. It does not build
or execute your application. When `Cargo.lock` already matches the workspace,
most checks without `--locked` need neither the network nor downloaded crates.
Pass `--locked --offline` to prevent lockfile changes and network access in every
case.

## Framework support

The `cargo web-doctor` command scans Axum projects. Its CLI and report
formats are experimental.

For the other frameworks, pass a pattern directly to the corresponding
library. Each check returns an optional [diagnostic](crates/web-doctor-core).

| Library | What it checks |
| --- | --- |
| [actix-doctor](crates/actix-doctor) | Colon-style parameters such as `/users/:id` |
| [rocket-doctor](crates/rocket-doctor) | Braces in place of Rocket's `<id>` syntax |
| [warp-doctor](crates/warp-doctor) | Empty or multi-segment arguments to `warp::path` |
| [salvo-doctor](crates/salvo-doctor) | Wildcards followed by another segment |
| [laravel-rust-doctor](crates/laravel-rust-doctor) | Required segments after optional parameters |

[laravel-doctor](crates/laravel-doctor) re-exports the Laravel Rust check and
provides a separate Cargo command. This independent tool checks Laravel Rust
route patterns only.

```sh
cargo install laravel-doctor --locked
cargo laravel-doctor check '/archive/{year?}/{month?}'
```

## Shared rules

The [core library](crates/web-doctor-core) provides diagnostics and reports.
Its optional `rust-rules` feature lets analyzers reuse checks for Cargo,
Dockerfiles, HTTP clients and request handlers.

## Development

```sh
cargo run -p web-doctor -- --help
cargo ci-test
```

See the [architecture](docs/design.md) for how analyzers share rule definitions
and reports, and the [contributor guide](CONTRIBUTING.md) for local checks.
