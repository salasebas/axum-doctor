# Release

Releases are intended to be managed by `release-plz` after the crate is
published and the GitHub release environment is configured.

Keep this checklist aligned with `.github/workflows/ci.yml`. If CI adds or
removes a release gate, update this file in the same change.

## Local preflight

Run the same checks as CI with locked dependencies:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo check --workspace --no-default-features --locked
cargo test --workspace --all-targets --all-features --locked
cargo test --workspace --doc --all-features --locked
cargo test --workspace --examples --all-features --locked
cargo doc --workspace --all-features --no-deps --locked
cargo publish --workspace --dry-run --locked
```

CI also checks the configured MSRV from `Cargo.toml` (`rust-version`) on both
all-features and no-default-features builds. Before a release, install or select
that toolchain and run:

```bash
cargo +1.91 check --workspace --all-features --locked
cargo +1.91 check --workspace --no-default-features --locked
```

CI uses `cargo nextest` for the main test run. If it is installed locally, run
it before the doc and example tests:

```bash
cargo nextest run --workspace --all-features --locked
```

If `cargo nextest` is not installed, the workspace `cargo test` command above is
the local fallback for the same test surface.

## Noise sweep

Before 0.1.0, and before later releases that add or materially change default
rules, run the manual guide in `docs/noise-sweeps.md`. This human-reviewed gate
must not upload raw reports automatically. A release is blocked by obvious
false positives in the minimum five-repo corpus unless they are fixed,
downgraded, or explicitly documented as accepted for that release.

## Package and install smoke

Review the package contents before publishing:

```bash
cargo package --workspace --list --locked
cargo publish --workspace --dry-run --locked
```

The workspace dry run packages `web-doctor-core` and verifies `axum-doctor`
against it. For the first release, [publish the new crate manually](https://release-plz.dev/docs/github/quickstart#2-set-the-cargo_registry_token-secret)
before enabling trusted publishing for it. Publish `web-doctor-core` before
`axum-doctor` so Cargo can resolve the dependency from crates.io.

When you repeat a dry run after editing the same version of the core, use
a fresh `--target-dir`. Cargo can reuse an older build of that version
from its temporary registry.

The `axum-doctor` package should include `Cargo.toml`, `LICENSE`, `README.md`,
`CHANGELOG.md`, `docs/`, `src/`, `tests/`, and any intended fixture artifacts,
and it should not include local scratch files, generated vendor trees, or
release artifacts.

Smoke the installed binary from the local checkout in an isolated Cargo home:

```bash
(
  tmp_cargo_home="$(mktemp -d)"
  trap 'rm -rf "$tmp_cargo_home"' EXIT

  export CARGO_HOME="$tmp_cargo_home"
  export PATH="$CARGO_HOME/bin:$PATH"

  cargo install --path . --locked --force
  command -v cargo-axum-doctor
  cargo-axum-doctor --version
  cargo axum-doctor --version
  cargo axum-doctor check --manifest-path fixtures/minimal_ok/Cargo.toml
)
```

The package name is `axum-doctor`; the installed binary must be
`cargo-axum-doctor` so `cargo axum-doctor ...` works as a Cargo subcommand.

## Compatibility review

Review the public Rust API facade before every release:

```bash
cargo axum-doctor inspect public-api
```

Compare the output with the compatibility notes in `docs/public-api.md`.

Review machine-readable output compatibility against `docs/output.md`:

- JSON: `version` is the JSON schema version, not the crate version. Additive
  fields can stay on the same schema version; removed, renamed, or retagged
  public fields require a schema version bump.
- Diagnostic ids are automation keys. Deprecate a rule id explicitly before
  replacing it.
- SARIF: run a smoke check and confirm the SARIF report still uses SARIF 2.1.0
  and the same processed diagnostics as JSON output.

```bash
cargo axum-doctor check --manifest-path fixtures/minimal_ok/Cargo.toml --format json
cargo axum-doctor check --manifest-path fixtures/minimal_ok/Cargo.toml --format sarif
```

Review docs and install instructions:

- `cargo doc --workspace --all-features --no-deps --locked` must render without warnings.
- The docs.rs target in `Cargo.toml` should continue to point at
  `https://docs.rs/axum-doctor`.
- README usage and install examples must match the current CLI behavior and
  binary name.
