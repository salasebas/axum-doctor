# Web Doctor

Static diagnostics for Rust web backends, starting with Axum.

Web Doctor reads your Cargo workspace and Rust source to flag issues such as
duplicate routes, misplaced middleware, and overly permissive CORS. Each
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
cargo web-doctor check --format json
cargo web-doctor check --profile ci --format sarif --output findings.sarif
```

`cargo web-doctor init` writes `web-doctor.toml` in a new workspace.
The scanner runs `cargo metadata` and reads files locally. It does not build
or execute your application. Pass `--locked --offline` to prevent lockfile
changes and network access during discovery.

## Framework support

Axum is the first supported framework. Web Doctor uses Cargo metadata to
select packages and applies the Axum analyzer's rules and configuration.
Other frameworks are planned. The CLI and report formats are experimental.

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
