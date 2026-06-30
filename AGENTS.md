# axum-doctor Agent Guide

This is a Rust workspace for `axum-doctor`, a diagnostic tool for Axum
applications. Keep this file operational: it should tell agents how to work in
the repo without restating the README.

## Repo Shape

- `src/lib.rs` contains reusable diagnostic logic.
- `src/main.rs` contains the CLI entry point.
- `tests/` should contain integration tests for public behavior once the
  diagnostic surface exists.
- The workspace currently has one package. Keep commands workspace-aware so
  future crates can be added without changing CI.
- The workspace forbids unsafe code.

## Working Rules

- Read nearby code and tests before changing behavior. Prefer existing module
  boundaries and error styles.
- Keep diffs focused. Do not mix documentation cleanup, behavior changes, and
  dependency upgrades unless the task asks for it.
- Use `rg` / `rg --files` for searches.
- Do not commit generated/vendor trees or local scratch files.
- Do not add dependencies casually. Keep optional framework integrations behind
  feature flags.
- Preserve user changes in the worktree and work around them.

## Checks

Run the narrowest checks that cover touched code plus plausible side effects:

```bash
cargo fmt --all --check
cargo clippy -p axum-doctor --all-targets --all-features -- -D warnings
cargo test -p axum-doctor --all-features
cargo test -p axum-doctor --doc --all-features
```

Use workspace-wide checks when touching shared configuration, features,
release metadata, or multiple crates:

```bash
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets --all-features
```

For feature boundaries, also check:

```bash
cargo check -p axum-doctor --no-default-features
```

If `cargo-nextest` is available, prefer:

```bash
cargo nextest run -p axum-doctor --all-features
```

## Rust Style

- Prefer private modules and explicitly exported public crate API.
- Prefer explicit `Result` errors over panics.
- `unwrap_used`, `expect_used`, and `panic` are workspace `warn` lints; under
  `-D warnings` they fail builds, including tests.
- Avoid boolean or ambiguous `Option` parameters in public APIs. Prefer enums,
  builders, or typed options when they make call sites self-documenting.
- Keep match statements exhaustive when practical.
- Use inline format arguments, collapse nested `if` statements when clear, and
  prefer method references over redundant closures.
- In tests, return `Result<(), Box<dyn std::error::Error>>` and use `?` for
  fallible setup instead of `.unwrap()` / `.expect()`.
- Prefer integration tests for public diagnostic behavior. Add unit tests close
  to private parsing or analysis logic when that makes edge cases clearer.
- Keep diagnostics structured. Avoid ad hoc string parsing when Rust syntax,
  route metadata, or future Axum-aware helpers can express the behavior.
- Avoid growing large modules. Add focused modules before files become hard to
  scan.

## Release Notes

- This workspace uses `release-plz` and Conventional Commits to manage release
  PRs and tags.
- Keep README claims aligned with implemented behavior.
- Do not hardcode future release versions in docs.
