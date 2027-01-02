# Releasing Web Doctor

Publish new crates once with Cargo. [Release-plz](.github/workflows/release-plz.yml)
handles later releases through the GitHub `release` environment.

## Local preflight

Run the [contributor checks](CONTRIBUTING.md#checks), including both Rust 1.91
checks. Update the checklist whenever [CI](.github/workflows/ci.yml) changes a
release requirement.

CI packages each crate without building it. After each merge to `main`, the
release workflow builds every package and publishes only if that succeeds. To
find failures before the merge, build the packages locally:

```bash
cargo publish --workspace --dry-run --locked
```

If you edit `web-doctor-core` or `web-doctor-engine` without changing its version,
repeat the dry run with a fresh `--target-dir`. Cargo can reuse an older build from
its temporary registry.

## Noise sweep

Before 0.1.0 and later releases that add or substantially change default
rules, [benchmark at least five repositories](crates/axum-doctor/docs/noise-sweeps.md).
Review the results manually. Never upload raw reports automatically.

Block the release until you fix each obvious false positive, downgrade it,
or document why you accept it for this release.

## Package contents

Compare `cargo package --workspace --list --locked` with the members in
[Cargo.toml](Cargo.toml). Exclude scratch files, generated vendor trees, and
release artifacts.

Check that `axum-doctor` includes `Cargo.toml`, `LICENSE`, `README.md`, `docs/`,
and `src/`. Keep integration tests in the repository because Cargo omits their
nested fixture packages.

## Install checks

Install both scanners in a temporary Cargo home and check their output.

```bash
(
  set -e
  manifest=crates/axum-doctor/fixtures/minimal_ok/Cargo.toml
  tmp_cargo_home="$(mktemp -d)"
  trap 'rm -rf "$tmp_cargo_home"' EXIT

  export CARGO_HOME="$tmp_cargo_home"
  export PATH="$CARGO_HOME/bin:$PATH"

  cargo install --path crates/web-doctor --locked
  cargo install --path crates/axum-doctor --locked
  cargo web-doctor --version
  cargo web-doctor check --manifest-path "$manifest"
  command -v cargo-axum-doctor
  cargo-axum-doctor --version
  cargo axum-doctor --version
  cargo axum-doctor check --manifest-path "$manifest"
  cargo axum-doctor inspect public-api
  cargo web-doctor check --manifest-path "$manifest" --format json
  cargo web-doctor check --manifest-path "$manifest" --format sarif
)
```

After installing `laravel-doctor`, check that
`cargo laravel-doctor check '/archive/{year?}/{month?}'` exits with code 0.
Append `/summary` to the pattern and expect `LRV2001` with exit code 1.

## Compatibility review

Compare `cargo axum-doctor inspect public-api` with the
[Rust API compatibility notes](crates/axum-doctor/docs/public-api.md).
Check the JSON and SARIF [output formats](crates/axum-doctor/docs/output.md).

- JSON `version` tracks the schema independently of the crate version.
  Bump it when removing, renaming, or retagging public fields. Adding fields
  alone requires no bump.
- Deprecate rule IDs before replacing them. Automation depends on them.
- Confirm SARIF 2.1.0 reports the same processed diagnostics as JSON.
- Check that `cargo ci-doc` renders without warnings and that
  [the Axum manifest](crates/axum-doctor/Cargo.toml) points to
  [docs.rs](https://docs.rs/axum-doctor).
- Verify README installation and usage examples against the current CLI and
  binary names.

## First publication

Use a crates.io account with a verified email and a token that can publish
new crates. Run `cargo login` locally if needed.

From a clean, verified commit, run only the commands for unpublished crates
in dependency order. If a step fails, check crates.io and resume at the
first unpublished crate. Published versions cannot be overwritten.

```bash
cargo publish --registry crates-io -p web-doctor-core --locked
cargo publish --registry crates-io -p web-doctor-engine --locked
cargo publish --registry crates-io -p axum-doctor --locked
cargo publish --registry crates-io -p web-doctor --locked
cargo publish --registry crates-io -p actix-doctor --locked
cargo publish --registry crates-io -p rocket-doctor --locked
cargo publish --registry crates-io -p warp-doctor --locked
cargo publish --registry crates-io -p salvo-doctor --locked
cargo publish --registry crates-io -p laravel-rust-doctor --locked
cargo publish --registry crates-io -p laravel-doctor --locked
```

Configure [trusted publishing](https://crates.io/docs/trusted-publishing)
for each crate. Use repository `salasebas/web-doctor`, workflow
`release-plz.yml`, and environment `release`. Update the binding if the
repository name changes.
