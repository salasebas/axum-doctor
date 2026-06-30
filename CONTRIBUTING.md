# Contributing

`axum-doctor` is an experimental Rust diagnostic tool for Axum applications.

## Setup

```bash
cargo install --locked cargo-nextest
lefthook install
```

`lefthook` and `cargo-nextest` are optional, but recommended for local checks.

## Checks

Run focused checks for the area you changed, then the workspace gate before
opening a pull request:

```bash
cargo fmt --all --check
cargo clippy -p axum-doctor --all-targets --all-features -- -D warnings
cargo nextest run -p axum-doctor --all-features
cargo test -p axum-doctor --doc --all-features
cargo check -p axum-doctor --no-default-features
cargo test --workspace --all-targets --all-features
cargo doc --all-features --no-deps
```

`unwrap_used`, `expect_used`, and `panic` are workspace `warn` lints, so under
`-D warnings` they fail the build, including tests.

## Pull Requests

Use Conventional Commit-style PR titles where possible.
