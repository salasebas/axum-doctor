# Roadmap

## v0.1

- Stabilize the current static check pipeline.
- Expand fixture coverage into snapshot tests.
- Add docs for each built-in rule.
- Harden route extraction across common multiline and nested-router patterns.

## v0.2

- Add `inspect routes`.
- Add `inspect deps`.
- Add baseline prune/stale reporting.
- Add GitHub annotation output.
- Add introduced-only CI reporting on top of stable fingerprints and changed
  file ranges.

## v0.3

- Add a minimal LSP over the scanner core and in-memory `FileOverlay` API.
- Split internals into workspace crates if the API has settled:
  `axum-doctor-core`, `axum-doctor-rules`, and `cargo-axum-doctor`.
- Add compiled rule packs for testing, observability, authz, idempotency,
  webhooks, and email.

## v1.0

- Stabilize JSON output and config schema.
- Keep rule IDs stable.
- Keep high-confidence false positives low across real Axum projects.
- Provide complete rule docs and CI examples.
