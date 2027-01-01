# Configuration

Run `cargo axum-doctor init` to create `axum-doctor.toml` or
`cargo web-doctor init` to create `web-doctor.toml`. Both commands require
`--yes` to overwrite an existing config. Run `cargo axum-doctor inspect config`
to see which file, paths, thresholds and rule settings apply.

Both CLIs and the Rust API search the workspace root for `web-doctor.toml`,
`.web-doctor.toml`, `axum-doctor.toml` and `.axum-doctor.toml` in that order.
They use the first match. Pass `--config ./ci/doctor.toml` to select a file relative
to your current directory. There is no global config.

This example checks for permissive CORS and missing auth markers.
The auth check skips the login and signup routes.

```toml
version = 1
profile = "prod"

[detect]
public_paths = ["/login", "/signup"]

[rules]
AXD3005 = "error"
AXD9001 = "warn"
```

Use exact paths in `health_paths`, `readiness_paths` and `public_paths`.
Only `public_paths` accepts a trailing `*` for prefix matching.
[AXD9001](rules/AXD9001.md) explains how to set `auth_extractors` and
`auth_middleware` using Rust identifiers.

Only version 1 is supported. Unknown fields and rule IDs cause exit 2 before
scanning. Overrides for [retired IDs](rules.md#retired-ids) produce a warning
and have no effect. See [Rules](rules.md#configure-a-rule) for severity,
confidence and activation settings.

## Failure thresholds

The `ci` profile defaults to `fail_on = "warn"`. The other profiles (`prod`,
the default, plus `dev`, `public-api`, `internal-api` and `saas`) default to
`"error"`. An explicit `fail_on` survives a profile change. **`init` writes
`fail_on = "error"`**. Remove that line to use the profile default.

CLI flags override environment variables, which override file settings.
Use `WEB_DOCTOR_PROFILE`, `WEB_DOCTOR_FAIL_ON`, `WEB_DOCTOR_FORMAT` and
`WEB_DOCTOR_INCLUDE_LOW_CONFIDENCE`. Each falls back to its `AXUM_DOCTOR_*`
equivalent.

A check exits 1 if any diagnostic reaches `fail_on` or the warning count
exceeds `max_warnings`. Set `fail_on` to `info`, `warn`, `error`, `critical`
or `off`. This command allows three warnings and fails on the fourth or any error.

```sh
cargo axum-doctor ci --fail-on error --max-warnings 3
```

## Path resolution

By default each selected package scans its own `src/**/*.rs`. A nested
workspace member owns its files even when you select only its parent.
Explicit `[paths]` patterns use gitignore syntax relative to the workspace root.

```toml
[paths]
include = ["server/core/src/**/*.rs", "server/core/build.rs"]
exclude = ["server/core/src/generated/**"]
```

An explicit `include` replaces the package default. An empty list scans
nothing. Excludes win, and `respect_gitignore = true` (the default) keeps
ignored files out of the scan. Check `paths.include_base` in `inspect config`
if a package unexpectedly has no files.

The scanner resolves symlinks, skips targets outside the workspace or in
another package, and reports each file once under its real path. To skip a
file, exclude its symlinks too.

## Suppressions

For a local exception, put `web-doctor:` or `axum-doctor:` in a Rust comment.
`ignore` covers the current and next line. Pair `begin-ignore` and `end-ignore`
with the same rule ID for a block.

```rust
// web-doctor: ignore AXD4004 reason="local debugging tool"
dbg!(&config);

// web-doctor: begin-ignore AXD7002 reason="legacy config loader"
let host = std::env::var("HOST")?;
let port = std::env::var("PORT")?;
// web-doctor: end-ignore AXD7002
```

By default AXD0006 flags missing reasons even for disabled rules. AXD0007
flags unused suppressions with reasons for enabled rules. Run
`cargo axum-doctor check --show-suppressions` to include suppressed findings.
They then count toward the failure threshold.

## Baseline

To accept existing findings, save their fingerprints once and pass the file
to subsequent checks. Matching findings no longer affect the exit code.

```sh
cargo axum-doctor baseline --write
cargo axum-doctor check --baseline axum-doctor-baseline.json
```

To use the file automatically, add this table to the config.

```toml
[baseline]
enabled = true
file = "axum-doctor-baseline.json"
```

`file` resolves from the config directory. CLI paths for `check --baseline`
and `baseline --output` resolve from the workspace root. Use `--output` on
each baseline operation if you choose a different file.

- `baseline --check` exits 1 for stale entries, including retired IDs. New
  findings alone do not fail this command.
- `baseline --prune` removes stale entries and preserves the remaining reasons.
  Both operations keep entries for disabled rules.
- `baseline --write` replaces the file with findings from enabled rules.

All three operations exit 2 without changing the file if a scanned source file
[fails to parse](rules/AXD0008.md). Fix or exclude the listed files first.

## CI

`cargo axum-doctor ci` runs `check --profile ci --locked`. This example fails
on warnings regardless of the configured threshold. GitHub Actions annotations
go to stderr and JSON goes to stdout.

```sh
cargo axum-doctor ci --fail-on warn --format json --github-annotations
```

For GitHub Code Scanning, use `--format sarif --output axum-doctor.sarif`.
In a new workspace, `cargo axum-doctor init --github-action` generates a
config and a workflow that uploads SARIF even when findings fail the check.

To check only findings absent from a previous run, save that run's
`check --format json` output as a local v1 report. The comparison uses
fingerprints and requires no Git fetch.

```sh
cargo axum-doctor ci --introduced-only --base-report base.json
```

## Cargo metadata policy

The scanner runs `cargo metadata --no-deps` and reads Axum versions from
`Cargo.lock`. It never runs project code, build scripts, Clippy or `cargo check`.

Cargo resolves dependencies for `inspect deps` and whenever the scanner cannot
determine versions reliably. Examples include missing or outdated lockfiles,
ambiguous versions, nonstandard sources and some optional dependencies or
patches. Cargo may contact registries, download crates and update the lockfile.

Use `--locked` to have Cargo verify the lockfile and reject changes. It can
still access the network. Add `--offline` to prevent network access once
the Cargo cache is populated.
