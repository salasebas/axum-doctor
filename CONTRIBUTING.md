# Contributing

See the [workspace design](docs/design.md) to choose a crate. Use
Conventional Commits for pull request titles when possible.

## Setup

We recommend Nextest and Lefthook for local checks. If you have Lefthook,
run `lefthook install` to enable the hooks.

```bash
cargo install --locked cargo-nextest
```

## Checks

Test your change first. Before opening a pull request, run the
[CI checks](.github/workflows/ci.yml) with the [Cargo aliases](.cargo/config.toml).
Without Nextest, replace `cargo ci-test` with `cargo test-all`.

```bash
cargo ci-fmt
cargo ci-clippy
cargo ci-feature-check
cargo test -p web-doctor-core --no-default-features --locked
cargo ci-test
cargo ci-doctest
cargo ci-examples
cargo ci-doc
cargo ci-publish-dry-run
```

Clippy treats warnings as errors, including `unwrap_used`, `expect_used`, and
`panic` in tests.

If you have the [minimum supported Rust version](Cargo.toml), check both
feature sets.

```bash
rustup run 1.91 cargo ci-msrv-check
rustup run 1.91 cargo ci-msrv-no-default
```

## Dependencies

The [audit workflow](.github/workflows/audit.yml) requires `cargo deny check`.
Run both commands locally if installed.

```bash
cargo deny check
cargo audit
```

Keep `deny.toml` warning-free. Remove unused license allowances and advisory
exceptions in the same change as the dependency update.
