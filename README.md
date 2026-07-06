# axum-doctor

`axum-doctor` is a production-readiness checker for Axum APIs.

It complements Rust-wide tools instead of replacing them:

- Clippy helps with general Rust lints.
- cargo-audit helps with RustSec advisories.
- cargo-deny helps with licenses, bans, sources, and dependency policy.
- cargo-machete helps with unused dependencies.
- axum-doctor focuses on Axum/API production issues: routes, middleware,
  shutdown, CORS, tracing, config, handlers, clients, pools, auth markers, and
  deployment hints.

## Status

This crate is early and experimental. The CLI and JSON schema are designed to be
stable, but may still change before `1.0`.

## Install

```bash
cargo install axum-doctor
```

The package name is `axum-doctor`. The installed binary is
`cargo-axum-doctor`, so Cargo can run it as a subcommand.

## Usage

```bash
cargo axum-doctor
cargo axum-doctor check
cargo axum-doctor check --format json
cargo axum-doctor check --format sarif
cargo axum-doctor check --profile prod
cargo axum-doctor check --introduced-only --base-report ./base-report.json
cargo axum-doctor check --manifest-path ./Cargo.toml
cargo axum-doctor check --package api
cargo axum-doctor rules
cargo axum-doctor explain AXD3005
cargo axum-doctor init --profile prod --yes
cargo axum-doctor baseline --write
cargo axum-doctor baseline --check
cargo axum-doctor baseline --prune
cargo axum-doctor inspect routes
cargo axum-doctor inspect deps
cargo axum-doctor inspect public-api
```

The default command is equivalent to `cargo axum-doctor check`.

## Current MVP

The current implementation is static by default and does not run project code,
build scripts, `cargo check`, or `cargo clippy`.

Implemented foundations:

- Cargo workspace/package discovery with `cargo_metadata`
- Config loading from `axum-doctor.toml` / `.axum-doctor.toml`
- Profiles: `dev`, `ci`, `prod`, `public-api`, `internal-api`, `saas`
- Rule severity overrides and `off` shortcuts
- Configured output format, rendered file output, and failure gates
- Rust source scanning with `syn`
- Axum route extraction for `.route(...)` method routers
- Route canonicalization for `{id}`, `:id`, `{*path}`, and `*path`
- Inline suppressions
- Baseline filtering plus `baseline --write`, `baseline --check`, and
  `baseline --prune`
- Introduced-only filtering from a local base JSON report
- Inspect commands for inferred routes, dependency versions, and public API
- Human, JSON, and SARIF output
- 30+ built-in MVP rules

## Example Output

```txt
error[AXD3005] Permissive CORS in production
  --> src/main.rs:12:1
   = A permissive CORS policy was detected in a production-like profile.
   = confidence: High
   = evidence(source): .layer(CorsLayer::permissive())
   = help: Configure explicit allowed origins, methods and headers for browser-facing APIs.
```

## Configuration

Create a starter config:

```bash
cargo axum-doctor init --profile prod --yes
```

Minimal config:

```toml
version = 1
profile = "prod"
fail_on = "error"
respect_gitignore = true

[project]
app_type = "public_api"
runtime = "container"
behind_proxy = true
uses_browser_clients = false

[rules]
AXD3005 = "error"
AXD11002 = "off"
```

See [design](docs/design.md), [configuration](docs/configuration.md),
[rules](docs/rules.md), [writing rules](docs/writing-rules.md),
[suppressions](docs/suppressions.md), [baseline](docs/baseline.md),
[output](docs/output.md), [public API](docs/public-api.md),
[extensions](docs/extensions.md), [editor and delta roadmap](docs/editor-and-delta.md),
[roadmap](docs/roadmap.md), and [CI](docs/ci.md).
