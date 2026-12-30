# Axum Doctor

`axum-doctor` is the Axum analyzer for [Web Doctor](https://github.com/salasebas/web-doctor).
It checks Axum APIs for production-readiness issues.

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
cargo axum-doctor check --fail-on warn --max-warnings 0
cargo axum-doctor check --include-low-confidence
cargo axum-doctor check --github-annotations
cargo axum-doctor check --verbose
cargo axum-doctor check --introduced-only --base-report ./base-report.json
cargo axum-doctor check --manifest-path ./Cargo.toml
cargo axum-doctor check --package api
cargo axum-doctor check --locked
cargo axum-doctor check --offline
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

### Route coverage

`check` and `inspect routes` exclude routes defined only in Cargo test targets,
`#[cfg(test)]` code, `#[test]` functions and `#[tokio::test]` functions.
Files shared with production still count. A test that mounts the application
under a different path does not change the reported production paths.

`cargo axum-doctor inspect routes` marks a package as partial when the
analyzer finds registrations it cannot resolve. Each `UNRESOLVED` entry
points to a call site. For example, `.routes(routes!(list, create))` is one
registration. The analyzer does not expand the macro or infer an endpoint
count from its arguments.

Checks on observed routes still run. When you turn on AXD2006 and AXD2007, they
skip packages with partial coverage because an unresolved registration could
provide a health or readiness endpoint.

## Current MVP

The current implementation is static by default and does not run project code,
build scripts, `cargo check`, or `cargo clippy`.

Implemented foundations:

- Cargo workspace/package discovery with `cargo_metadata`
- Shared `web-doctor.toml` configuration with `axum-doctor.toml` support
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
- CI-oriented exit gates, warning budgets, GitHub annotations, and verbose
  human scan counters
- 30+ built-in MVP rules

## Trust and Privacy

`axum-doctor` does not collect or send telemetry. Source text, diagnostics, and
rendered reports stay local unless you redirect, upload, or otherwise share the
output.

By default, the scanner reads Rust files under each selected package's `src/`
directory. A nested workspace member owns its own files even when you select
only the parent. The scanner resolves symlinks before reading files and skips
targets outside the workspace or in another package. It scans a file once, no
matter how many symlinks lead to it, and reports findings under the real path.
To skip a file, exclude its symlinks too.

Workspace discovery runs `cargo metadata --no-deps` and reads `Cargo.lock`. When
the lockfile cannot answer for the workspace, Cargo resolves the dependencies. It
may then consult configured registries, download crates and, without `--locked`,
update the lockfile. With `--locked`, Cargo also resolves the dependencies to
verify the lockfile, but it downloads crates only in those cases. Pass
`--offline` to prevent network access and `--locked` to require an up-to-date
lockfile. The `ci` subcommand passes `--locked` by default. Add `--offline` there
when CI has a pre-populated Cargo cache. See the
[Cargo metadata policy](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/configuration.md#cargo-metadata-policy).

## Example Output

With `AXD3005 = "error"` in the config:

```txt
error[AXD3005] Permissive CORS in production
  --> src/main.rs:12:1
   = A permissive CORS policy was detected in a production-like profile.
   = confidence: High
   = evidence(source): .layer(CorsLayer::permissive())
   = help: Configure explicit allowed origins, methods and headers for browser-facing APIs.

summary:
  critical: 0
  error: 1
  warning: 0
  info: 0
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
AXD1003 = "off"
```

Some rules, such as AXD3005, are off by default. Run `cargo axum-doctor rules`
to see the default for each rule.

See [design](https://github.com/salasebas/web-doctor/blob/main/docs/design.md), [configuration](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/configuration.md),
[rules](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/rules.md), [writing rules](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/writing-rules.md),
[suppressions](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/suppressions.md), [baseline](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/baseline.md),
[output](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/output.md), [public API](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/public-api.md),
[extensions](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/extensions.md), [editor and delta roadmap](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/editor-and-delta.md),
[roadmap](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/roadmap.md), and [CI](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/ci.md).
