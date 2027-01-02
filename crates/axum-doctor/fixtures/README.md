# Axum rule fixtures

Create a minimal Cargo project per scenario with `Cargo.toml`, `src/main.rs`
or `src/lib.rs`, and `expected-diagnostics.json`. Fixtures must work without
running project code, build scripts or external services. The matrix enables
opt-in rules unless the fixture's `axum-doctor.toml` configures them.

Every built-in rule needs a positive `expect` entry. Add a second case that
should pass. This example comes from [cors_builder_chains](cors_builder_chains/).

```json
{
  "version": 1,
  "expect": [
    { "id": "AXD3006", "severity": "error", "file_suffix": "src/conflict.rs", "line": 7 },
    { "id": "AXD3006", "severity": "error", "file_suffix": "src/very_permissive.rs", "line": 4 }
  ],
  "allow_extra_diagnostics": false
}
```

- Each `expect` entry matches one distinct diagnostic. Only `id` is required.
  Add stable location fields, severity or `message_contains` when relevant.
- Unexpected findings fail by default. For a clean case, use `"expect": []`.
  If unrelated findings are allowed, use `absent` to forbid specific matches.
- Use `summary` to check counts for `suppressed`, `baseline_ignored` or `baseline_stale`.

Run `cargo test -p axum-doctor --all-features --test integration fixtures::` from the workspace root.
See [Writing rules](../docs/writing-rules.md) for registration and metadata checks.
