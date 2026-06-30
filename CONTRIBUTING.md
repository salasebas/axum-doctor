# Contributing

`axum-doctor` is an experimental Rust diagnostic tool for Axum applications.

## Setup

```bash
cargo install --locked cargo-nextest
lefthook install
```

`lefthook` and `cargo-nextest` are optional, but recommended for local checks.

## Checks

Run focused checks for the area you changed, then the same gates CI runs before
opening a pull request:

```bash
cargo ci-fmt
cargo ci-clippy
cargo ci-feature-check
cargo ci-test
cargo ci-doctest
cargo ci-examples
cargo ci-doc
cargo ci-publish-dry-run
```

CI also checks the declared MSRV from `Cargo.toml`. If Rust 1.91 is installed
locally, run:

```bash
rustup run 1.91 cargo check -p axum-doctor --all-features --locked
rustup run 1.91 cargo check -p axum-doctor --no-default-features --locked
```

The equivalent aliases are `cargo ci-msrv-check` and
`cargo ci-msrv-no-default`; run them through `rustup run 1.91` when verifying
MSRV locally.

`unwrap_used`, `expect_used`, and `panic` are workspace `warn` lints, so under
`-D warnings` they fail the build, including tests.

## Security Tooling

The required dependency policy gate is `cargo deny check` in GitHub Actions.
When the tools are installed locally, also run:

```bash
cargo deny check
cargo audit
```

Keep `deny.toml` warning-free. If a license allowance or advisory ignore is no
longer used, remove it in the same change that updates dependencies.

## Pull Requests

Use Conventional Commit-style PR titles where possible.
