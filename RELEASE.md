# Releasing Web Doctor

Publish each new crate once with Cargo. Subsequent releases use
`release-plz` and the GitHub `release` environment.

Keep this checklist aligned with `.github/workflows/ci.yml`. If CI adds or
removes a release gate, update this file in the same change.

## Local preflight

Run the same checks as CI with locked dependencies:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo check --workspace --no-default-features --locked
cargo test -p web-doctor-core --no-default-features --locked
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
rules, run the manual guide in `crates/axum-doctor/docs/noise-sweeps.md`. This human-reviewed gate
must not upload raw reports automatically. A release is blocked by obvious
false positives in the minimum five-repo corpus unless they are fixed,
downgraded, or explicitly documented as accepted for that release.

## Package and install smoke

Review the package contents before publishing:

```bash
cargo package --workspace --list --locked
cargo publish --workspace --dry-run --locked
```

The workspace dry run builds the packages in dependency order. Compare
the package list with the workspace members in `Cargo.toml`. For an initial
release, select only packages that have not been published yet.

### First publication

Use an account with a verified email address and a crates.io API token
that can publish new crates. Run `cargo login` locally if needed. From a
clean, verified commit, publish each new package once in dependency order.

```bash
cargo publish --registry crates-io -p web-doctor-core --locked
cargo publish --registry crates-io -p axum-doctor --locked
cargo publish --registry crates-io -p web-doctor --locked
cargo publish --registry crates-io -p actix-doctor --locked
cargo publish --registry crates-io -p rocket-doctor --locked
cargo publish --registry crates-io -p warp-doctor --locked
cargo publish --registry crates-io -p salvo-doctor --locked
cargo publish --registry crates-io -p laravel-rust-doctor --locked
cargo publish --registry crates-io -p laravel-doctor --locked
```

If a step fails, check the registry and resume at the first unpublished
package. A published version cannot be overwritten. Configure
[trusted publishing](https://crates.io/docs/trusted-publishing) on each
crate for `salasebas/web-doctor`, workflow `release-plz.yml`, environment
`release`. Keep that binding aligned with the repository name.

When you repeat a dry run after editing the same version of the core, use
a fresh `--target-dir`. Cargo can reuse an older build of that version
from its temporary registry.

The `axum-doctor` package should include `Cargo.toml`, `LICENSE`, `README.md`,
`docs/` and `src/`. Keep its integration tests in the repository because
Cargo omits the nested fixture packages they require. Check that no local
scratch files, generated vendor trees or release artifacts are included.

After installing `laravel-doctor`, verify the route command with
`cargo laravel-doctor check '/archive/{year?}/{month?}'`. The command should
exit with code 0. Adding `/summary` to that pattern should produce `LRV2001`
and exit with code 1.

Smoke the two workspace scanners from the local checkout in an isolated Cargo home:

```bash
(
  tmp_cargo_home="$(mktemp -d)"
  trap 'rm -rf "$tmp_cargo_home"' EXIT

  export CARGO_HOME="$tmp_cargo_home"
  export PATH="$CARGO_HOME/bin:$PATH"

  cargo install --path crates/web-doctor --locked
  cargo install --path crates/axum-doctor --locked
  cargo web-doctor --version
  cargo web-doctor check --manifest-path crates/axum-doctor/fixtures/minimal_ok/Cargo.toml
  command -v cargo-axum-doctor
  cargo-axum-doctor --version
  cargo axum-doctor --version
  cargo axum-doctor check --manifest-path crates/axum-doctor/fixtures/minimal_ok/Cargo.toml
)
```

## Compatibility review

Review the public Rust API facade before every release:

```bash
cargo axum-doctor inspect public-api
```

Compare the output with the compatibility notes in `crates/axum-doctor/docs/public-api.md`.

Review machine-readable output compatibility against `crates/axum-doctor/docs/output.md`:

- JSON: `version` is the JSON schema version, not the crate version. Additive
  fields can stay on the same schema version; removed, renamed, or retagged
  public fields require a schema version bump.
- Diagnostic ids are automation keys. Deprecate a rule id explicitly before
  replacing it.
- SARIF: run a smoke check and confirm the SARIF report still uses SARIF 2.1.0
  and the same processed diagnostics as JSON output.

```bash
cargo web-doctor check --manifest-path crates/axum-doctor/fixtures/minimal_ok/Cargo.toml --format json
cargo web-doctor check --manifest-path crates/axum-doctor/fixtures/minimal_ok/Cargo.toml --format sarif
```

Review docs and install instructions:

- `cargo doc --workspace --all-features --no-deps --locked` must render without warnings.
- The docs.rs target in `crates/axum-doctor/Cargo.toml` should continue to point at
  `https://docs.rs/axum-doctor`.
- README usage and install examples must match the current CLI behavior and
  binary name.
