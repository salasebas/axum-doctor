# Axum Doctor

`axum-doctor` checks Axum applications for issues such as duplicate routes,
outdated path syntax, and database pools created inside handlers.
It's part of [Web Doctor](https://github.com/salasebas/web-doctor).
The CLI and JSON schema may change before 1.0.

## Check a project

Run these commands in your Cargo workspace.

```bash
cargo install axum-doctor
cargo axum-doctor
```

The default command runs `check`. Use a rule ID from the report to look up
a finding and its suggested fix.

```bash
cargo axum-doctor explain AXD2003
```

To check one package, run `cargo axum-doctor check --package api` with your
package name in place of `api`.

## Configure checks

Run `cargo axum-doctor rules` to see which checks run by default.
For example, to flag permissive CORS in production, add this to
`web-doctor.toml` or `axum-doctor.toml` at the workspace root.

```toml
profile = "prod"

[rules]
AXD3005 = "error"
```

Run `cargo axum-doctor inspect config` to verify the settings.
See the [rule catalog](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/rules.md)
and [configuration reference](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/configuration.md)
for overrides, file selection, and baselines.

## Run in CI

```bash
cargo axum-doctor ci --fail-on warn --format json
```

`ci` selects the CI profile and requires an up-to-date `Cargo.lock`.
`--fail-on warn` overrides the threshold written by `init`.
Use `--format sarif` for GitHub code scanning.
See [report formats](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/output.md)
or [call the analyzer from Rust](https://github.com/salasebas/web-doctor/blob/main/crates/axum-doctor/docs/public-api.md).

## Check route coverage

`cargo axum-doctor inspect routes` lists the routes the analyzer found.
Both `check` and `inspect routes` skip routes defined only in Cargo test targets,
`#[cfg(test)]` code, `#[test]` functions, or `#[tokio::test]` functions.
Test mounts leave production paths unchanged.

Each `UNRESOLVED` entry marks one registration the analyzer could not resolve.
For example, `.routes(routes!(list, create))` counts as one registration.
So does a `.route(...)` call inside a loop or branch.
The analyzer checks known routes, but the health and readiness rules
(`AXD2006` and `AXD2007`) skip packages with partial coverage.

## What the scan reads

By default, the scanner reads Rust files under each selected package's `src/`.
It sends no telemetry and keeps source and reports local.
It runs Cargo metadata commands without building or running your project.

Cargo may contact registries, download crates, or update `Cargo.lock` when it
resolves dependencies. Pass `--locked` to prevent lockfile changes.
Add `--offline` to prevent network access once the Cargo cache is populated.
